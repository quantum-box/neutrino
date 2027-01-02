mod common;

use chat_server::{now_ms, phone, Push, Signer, Sms, State, Way, Who, RESTART_WAIT};
use common::*;
use futures_util::StreamExt;
use jsonwebtoken::{jwk::{Jwk, JwkSet}, Algorithm, EncodingKey, Header};
use reqwest::Method;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

/// Signs a longer list on `by`, starting from what the server has.
async fn change(s: &Server, by: &Person, add: Value, remove: Value) -> Value {
    let list = &s.get(&by.token, "/v1/keys").await["list"];
    keys_ask(json!({ "op": "change", "account": by.id, "pin": by.mine["pin"], "list": list, "device": by.secret, "add": add, "remove": remove }))
}

async fn put(s: &Server, who: &str, body: Value) -> (u16, Value) {
    s.call(who, Method::PUT, "/v1/keys/list", body).await
}

/// Moves the account to a new number, as only its owner's recovery code allows.
async fn move_to(s: &Server, a: &Person, number: &str) -> u16 {
    let ticket = s.ticket(number).await["ticket"].clone();
    let keys = s.get(&a.token, "/v1/keys").await;
    let signed = keys_ask(json!({ "op": "swap_login", "account": a.id, "list": keys["list"], "code": a.recovery["code"], "sealed": keys["sealed"], "ticket": ticket }));
    s.post(&a.token, "/v1/logins", json!({ "ticket": ticket, "signature": signed["signature"] })).await.0
}

async fn home_status(s: &Server, who: &str) -> u16 {
    s.call(who, Method::GET, "/v1/home", Value::Null).await.0
}

/// What a device prepares to begin anew under an account number of its own choosing.
fn anew(new: &Person) -> Value {
    keys_ask(json!({ "op": "person", "account": uuid::Uuid::new_v4().to_string(), "device": new.secret }))
}

#[test]
fn numbers_are_read_the_way_people_write_them() {
    for same in ["09012345678", "090-1234-5678", "０９０－１２３４－５６７８", "+81 90 1234 5678", "+81(0)90-1234-5678"] {
        assert_eq!(phone(same).as_deref(), Some("+819012345678"), "{same}");
    }
    for wrong in ["", "0312345678", "0901234567", "090123456789", "+1 415 555 0100", "0901234567x", "9012345678"] {
        assert_eq!(phone(wrong), None, "{wrong}");
    }
}

#[tokio::test]
async fn a_code_works_once_and_cannot_be_guessed() {
    let s = Server::start(None).await;
    let number = "09012345678";
    let send = || s.post("", "/v1/phone", json!({ "phone": number }));
    let check = |sent: &Value, code: &str| {
        let body = json!({ "request": sent["request"], "code": code });
        async { s.post("", "/v1/phone/check", body).await }
    };
    assert_eq!(check(&json!({ "request": "x" }), "000000").await.0, 410);
    let (status, first) = send().await;
    assert_eq!(status, 200);
    assert_eq!(send().await.0, 429, "not twice in a row");
    let code = s.code(number);
    let wrong = if code == "000000" { "000001" } else { "000000" };
    for _ in 0..5 {
        assert_eq!(check(&first, wrong).await.0, 400);
    }
    assert_eq!(check(&first, &code).await.0, 410, "five wrong guesses end it");

    let age = |by: i64| chat_server::db::query("UPDATE sms SET sent_at = sent_at - ?").bind(by).execute(&s.state.db);
    age(31_000).await.unwrap();
    let mine = send().await.1;
    let code = s.code(number);
    // Someone else who knows the number has guesses of their own, not mine.
    age(31_000).await.unwrap();
    let other = send().await.1;
    let wrong = if s.code(number) == "000000" { "000001" } else { "000000" };
    for _ in 0..6 {
        check(&other, wrong).await;
    }
    let mut last = Value::Null;
    assert_eq!(check(&mine, &code).await.0, 200);
    assert_eq!(check(&mine, &code).await.0, 410, "used up");
    for _ in 0..2 {
        age(31_000).await.unwrap();
        let (status, sent) = send().await;
        assert_eq!(status, 200);
        last = sent;
    }
    age(31_000).await.unwrap();
    assert_eq!(send().await.0, 429, "five an hour");
    chat_server::db::query("UPDATE phone_codes SET expires_at = ?").bind(now_ms()).execute(&s.state.db).await.unwrap();
    assert_eq!(check(&last, &s.code(number)).await.0, 410, "too late");
}

#[tokio::test]
async fn a_mistake_in_the_form_does_not_use_the_ticket_up() {
    let s = Server::start(None).await;
    s.join("aoi").await;
    let ticket = s.ticket("08000000001").await;
    assert_eq!(s.sign_up("aoi", "x", "", &ticket).await.0, 409, "the ID is taken");
    assert_eq!(s.sign_up("haru", "x", "", &ticket).await.0, 200);
    assert_eq!(s.sign_up("mei", "x", "", &ticket).await.0, 410);
    let old = s.ticket("08000000002").await;
    chat_server::db::query("UPDATE tickets SET expires_at = ?").bind(now_ms()).execute(&s.state.db).await.unwrap();
    assert_eq!(s.sign_up("mei", "x", "", &old).await.0, 410);
}

#[tokio::test]
async fn an_id_that_is_taken_is_told_before_signing_up() {
    let s = Server::start(None).await;
    s.join("aoi").await;
    let ticket = s.ticket("08000000001").await;
    let ask = |ticket: &Value, handle: &str| {
        let wish = json!({ "ticket": ticket["ticket"], "handle": handle });
        async { s.post("", "/v1/signup/check", wish).await }
    };
    assert_eq!(ask(&ticket, "aoi").await, (200, json!({ "free": false })));
    assert_eq!(ask(&ticket, "haru").await, (200, json!({ "free": true })));
    assert_eq!(ask(&ticket, "Haru").await.0, 400);
    assert_eq!(ask(&json!({ "ticket": "x" }), "aoi").await.0, 410, "not to just anybody");
    assert_eq!(s.sign_up("haru", "x", "", &ticket).await.0, 200, "asking does not use the ticket up");
    assert_eq!(ask(&ticket, "mei").await.0, 410);

    let other = s.ticket("08000000002").await;
    let mut last = 0;
    for _ in 0..31 {
        last = ask(&other, "aoi").await.0;
    }
    assert_eq!(last, 429, "against trying many IDs");
    // Over a minute's end the count begins anew, but signing up never depends on it.
    assert_eq!(s.sign_up("mei", "x", "", &other).await.0, 200);
}

#[tokio::test]
async fn the_phone_number_alone_opens_nothing() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    s.seal(&b.token, &room, "1", "x").await;

    let thief = s.new_device(&a).await;
    for path in ["/v1/home", "/v1/invite", "/v1/users/haru", "/v1/mls/look", &format!("/v1/mls/rooms/{room}/envelopes?after=0")] {
        assert_eq!(s.call(&thief.token, Method::GET, path, Value::Null).await.0, 403, "{path}");
    }
    assert_eq!(s.seal(&thief.token, &room, "2", "x").await.0, 403);
    assert_eq!(s.post(&thief.token, "/v1/bots", register(&a, &keys::Bot::generate().unwrap().0, "x")).await.0, 403);
    assert_eq!(s.post(&thief.token, "/v1/logins", json!({ "ticket": "x", "signature": "" })).await.0, 403);
    let mut request = format!("ws://{}/v1/ws", s.base).into_client_request().unwrap();
    request.headers_mut().insert("authorization", format!("Bearer {}", thief.token).parse().unwrap());
    assert!(tokio_tungstenite::connect_async(request).await.is_err());

    // It cannot let itself in either, nor swap the way back.
    let keys = s.get(&thief.token, "/v1/keys").await;
    assert_eq!(keys["active"], false);
    assert!(!keys.to_string().contains("目印"));
    assert_eq!(change(&s, &thief, json!([thief.key]), json!([])).await["error"], "not_listed");
    let own = keys_ask(json!({ "op": "person", "account": a.id, "device": thief.secret }));
    assert_eq!(put(&s, &thief.token, json!({ "list": own["mine"]["list"] })).await.0, 409);
    let sealed = json!({ "sealed": own["recovery"]["sealed"], "box": own["recovery"]["box"], "old": keys["sealed"], "signature": "00" });
    assert_eq!(s.call(&thief.token, Method::PUT, "/v1/keys/sealed", sealed).await.0, 403);

    // A device key someone has only seen is no use without its other half.
    let ticket = s.ticket(&a.phone).await;
    let mut claim = proof(&thief.secret, &ticket, "x");
    claim["device"] = a.key.clone();
    assert_eq!(s.post("", "/v1/signin", claim).await.0, 400);
}

#[tokio::test]
async fn another_device_lets_a_new_one_in_and_removes_a_lost_one() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    let mut pad = s.new_device(&a).await;
    let two = change(&s, &a, json!([pad.key]), json!([])).await;
    assert_eq!(put(&s, &a.token, json!({ "list": two["list"] })).await.0, 200);
    assert_eq!(home_status(&s, &pad.token).await, 200, "let in without signing in again");
    assert_eq!(s.get(&b.token, "/v1/home").await["lists"][&a.id], two["list"], "friends get the new list");
    pad.mine = two.clone();

    // Two changes at once: the later one has to start again from the new list.
    let c = s.new_device(&a).await;
    let from_pad = change(&s, &pad, json!([c.key]), json!([])).await;
    let mut request = format!("ws://{}/v1/ws", s.base).into_client_request().unwrap();
    request.headers_mut().insert("authorization", format!("Bearer {}", a.token).parse().unwrap());
    let (mut live, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    let without_phone = change(&s, &pad, json!([]), json!([a.key])).await;
    let new = keys_ask(json!({ "op": "new_code", "account": a.id, "list": without_phone["list"], "code": a.recovery["code"], "sealed": a.recovery["sealed"], "device": pad.secret, "n": 1 }));
    assert_eq!(put(&s, &pad.token, json!({ "list": without_phone["list"], "swap": new })).await.0, 200);
    assert_eq!(put(&s, &pad.token, json!({ "list": from_pad["list"] })).await.0, 409);
    assert_eq!(put(&s, &pad.token, json!({ "list": two["list"] })).await.0, 409, "an old list");

    // The lost phone is out at once, with its live connection, and stays out.
    assert_eq!(home_status(&s, &a.token).await, 401);
    let ended = async { while let Some(Ok(m)) = live.next().await { if m.is_close() { break } } };
    tokio::time::timeout(std::time::Duration::from_secs(5), ended).await.expect("still connected");
    let (status, refused) = s.sign_in(&a.phone, &a.secret).await;
    assert_eq!((status, &refused["list"]), (409, &without_phone["list"]), "with the proof that it was removed");
    assert_eq!(s.seal(&pad.token, &room, "1", "x").await.0, 200);
    assert_eq!(s.get(&pad.token, "/v1/keys").await["sealed"], new["sealed"]);
}

#[tokio::test]
async fn the_recovery_code_opens_the_account_on_a_new_phone() {
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    let new = s.new_device(&a).await;
    let keys = s.get(&new.token, "/v1/keys").await;
    let recover = |code: &Value| keys_ask(json!({ "op": "recover", "account": a.id, "list": keys["list"], "device": new.secret, "code": code, "sealed": keys["sealed"], "remove": [a.key] }));
    assert_eq!(recover(&json!("ABCD-ABCD-ABCD-ABCD-ABCD-ABCD-ABCD"))["error"], "bad_code");
    let back = recover(&a.recovery["code"]);
    let (status, body) = put(&s, &new.token, json!({ "list": back["list"] })).await;
    assert_eq!((status, &body["active"]), (200, &json!(true)));
    assert_eq!((home_status(&s, &new.token).await, home_status(&s, &a.token).await), (200, 401));
    assert_eq!(back["pin"]["person"], a.mine["pin"]["person"], "friends see the same person");
}

#[tokio::test]
async fn starting_over_waits_for_an_objection_and_shows_as_a_new_key() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    s.seal(&b.token, &room, "0", "x").await;
    let desk = s.room(&a, "secretary").await;
    assert_eq!(s.seal(&a.token, &desk, "q", "x").await.1["result"], "accepted");
    let (bot, bot_key) = keys::Bot::generate().unwrap();
    assert_eq!(s.post(&a.token, "/v1/bots", register(&a, &bot, "天気")).await.0, 200);
    let bot_token = text(&bot_in(&s, &bot_key).await.1["session"]["token"]);
    let new = s.new_device(&a).await;
    let own = anew(&new);
    let ask = || s.post(&new.token, "/v1/restart", json!({ "list": own["mine"]["list"], "sealed": own["recovery"]["sealed"], "box": own["recovery"]["box"] }));
    let finish = || s.post(&new.token, "/v1/restart/finish", json!({}));
    let ready = ask().await.1["ready_at"].as_i64().unwrap();
    assert!((ready - now_ms() - RESTART_WAIT).abs() < 10_000);
    assert_eq!(ask().await.1["ready_at"], ready, "asking again changes nothing");
    assert_eq!(finish().await.0, 409);
    // The phone still on the list sees it and says no.
    assert_eq!(s.get(&a.token, "/v1/keys").await["restart"]["device"], new.key);
    s.call(&a.token, Method::DELETE, "/v1/restart", Value::Null).await;
    assert_eq!(finish().await.0, 401, "and shows it out");
    let new = s.new_device(&a).await;
    let own = anew(&new);
    let ask = || s.post(&new.token, "/v1/restart", json!({ "list": own["mine"]["list"], "sealed": own["recovery"]["sealed"], "box": own["recovery"]["box"] }));
    let finish = || s.post(&new.token, "/v1/restart/finish", json!({}));
    assert_eq!(ask().await.0, 200);
    chat_server::db::query("UPDATE restarts SET ready_at = 0").execute(&s.state.db).await.unwrap();
    assert_eq!(s.post(&a.token, "/v1/restart/finish", json!({})).await.0, 409, "only the device that asked");
    let (status, done) = finish().await;
    assert_eq!((status, &done["user"]["handle"]), (200, &json!("aoi")));
    let id = text(&done["user"]["id"]);
    assert_eq!(json!(id), own["mine"]["pin"].get("account").cloned().unwrap_or(json!(id)));
    assert_ne!(id, a.id);
    assert_eq!(finish().await.1["user"]["id"], json!(id), "the answer may get lost");
    assert_eq!((home_status(&s, &new.token).await, home_status(&s, &a.token).await), (200, 401));
    // To the friend this is somebody else, who asks to be let in.
    let theirs = s.get(&b.token, "/v1/home").await;
    assert_eq!((&theirs["friends"], &theirs["requests"][0]["id"]), (&json!([]), &json!(id)));
    assert_eq!(theirs["closed"][&a.id], json!(id));
    let old = theirs["rooms"].as_array().unwrap().iter().find(|r| r["id"] == json!(room)).unwrap();
    assert!(old["members"].as_array().unwrap().iter().any(|m| m["id"] == json!(a.id)), "the chat stays to be read");
    // The old list stays, or nobody could judge what the old number did.
    assert_eq!(s.get(&b.token, &format!("/v1/mls/people/{}/list", a.id)).await["list"], a.mine["list"]);
    assert_eq!(s.get(&b.token, "/v1/mls/look").await["closed"], json!([a.id]));
    // Whoever only has the number gets nothing of what was there before.
    let mine = s.get(&new.token, "/v1/home").await;
    assert!(!mine.to_string().contains("目印") && !mine.to_string().contains(&room), "{mine}");
    assert_eq!(s.seal(&new.token, &room, "1", "x").await.1["result"], "refused");
    assert_eq!(home_status(&s, &bot_token).await, 401);
    assert_eq!(bot_in(&s, &bot_key).await.0, 404);
    // Signing in with the number leads to the new account from now on.
    assert_eq!(s.ticket(&a.phone).await["user"]["id"], json!(id));
    assert_eq!(s.post(&b.token, &format!("/v1/friends/{id}/accept"), json!({})).await.0, 200);
}

#[tokio::test]
async fn a_bot_goes_on_when_a_device_of_its_owner_is_lost() {
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    let mut pad = s.new_device(&a).await;
    let two = change(&s, &a, json!([pad.key]), json!([])).await;
    assert_eq!(put(&s, &a.token, json!({ "list": two["list"] })).await.0, 200);
    pad.mine = two;
    let mac = s.new_device(&a).await;
    let three = change(&s, &a, json!([mac.key]), json!([])).await;
    assert_eq!(put(&s, &a.token, json!({ "list": three["list"] })).await.0, 200);
    let (bot, bot_key) = keys::Bot::generate().unwrap();
    assert_eq!(s.post(&a.token, "/v1/bots", register(&a, &bot, "x")).await.0, 200);
    let bot = text(&bot_in(&s, &bot_key).await.1["session"]["token"]);
    let mac = Person { mine: three, ..mac };
    let out = change(&s, &mac, json!([]), json!([mac.key])).await;
    assert_eq!(put(&s, &mac.token, json!({ "list": out["list"] })).await.0, 200);
    assert_eq!(home_status(&s, &bot).await, 200);
    // Taken off by another device that does not have the recovery code.
    let without = change(&s, &pad, json!([]), json!([a.key])).await;
    assert_eq!(put(&s, &pad.token, json!({ "list": without["list"] })).await.0, 200);
    // It never held anything of the bot.
    assert_eq!(home_status(&s, &bot).await, 200);
    let new = keys_ask(json!({ "op": "new_code", "account": a.id, "list": without["list"], "code": a.recovery["code"], "sealed": a.recovery["sealed"], "device": pad.secret, "n": 1 }));
    assert_eq!(s.call(&pad.token, Method::PUT, "/v1/keys/sealed", new).await.0, 200);
    assert_eq!(home_status(&s, &bot).await, 200);
}

#[tokio::test]
async fn giving_up_while_waiting_leaves_no_warning_behind() {
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    let new = s.new_device(&a).await;
    let own = anew(&new);
    assert_eq!(s.post(&new.token, "/v1/restart", json!({ "list": own["mine"]["list"], "sealed": own["recovery"]["sealed"], "box": own["recovery"]["box"] })).await.0, 200);
    assert_eq!(s.post(&new.token, "/v1/logout", json!({})).await.0, 200);
    let keys = s.get(&a.token, "/v1/keys").await;
    assert_eq!((&keys["restart"], keys["devices"].as_array().unwrap().len()), (&Value::Null, 1));
}

/// An account begun anew takes along that it was turned away, and its deletion takes the old one along.
#[tokio::test]
async fn what_was_before_a_new_beginning_is_not_forgotten() {
    let s = Server::start(None).await;
    let (a, b, c) = (s.join("aoi").await, s.join("haru").await, s.join("mei").await);
    let room = s.befriend(&a, &b, "haru").await;
    s.befriend(&a, &c, "mei").await;
    let link = text(&s.get(&c.token, "/v1/invite").await["url"]).rsplit('/').next().unwrap().to_owned();
    assert_eq!(s.call(&c.token, Method::DELETE, &format!("/v1/friends/{}", a.id), Value::Null).await.0, 200);
    let new = s.new_device(&a).await;
    let own = anew(&new);
    s.post(&new.token, "/v1/restart", json!({ "list": own["mine"]["list"], "sealed": own["recovery"]["sealed"], "box": own["recovery"]["box"] })).await;
    chat_server::db::query("UPDATE restarts SET ready_at = 0").execute(&s.state.db).await.unwrap();
    let id = text(&s.post(&new.token, "/v1/restart/finish", json!({})).await.1["user"]["id"]);
    s.post(&new.token, &format!("/v1/invites/{link}/accept"), json!({})).await;
    let friends: i64 = chat_server::db::query_scalar("SELECT COUNT(*) FROM friends WHERE status = 'accepted' AND ? IN (user_id, friend_id) AND ? IN (user_id, friend_id)").bind(&id).bind(&c.id).fetch_one(&s.state.db).await.unwrap();
    assert_eq!(friends, 0, "the old link is not enough");
    // Nothing stays of the secretary of an account that is over.
    let desk: String = chat_server::db::query_scalar("SELECT id FROM rooms WHERE direct_key = 'secretary:' || ?").bind(&a.id).fetch_one(&s.state.db).await.unwrap();
    assert_eq!(chat_server::db::query_scalar::<i64>("SELECT COUNT(*) FROM envelopes WHERE room_id = ?").bind(&desk).fetch_one(&s.state.db).await.unwrap(), 0);
    s.call(&new.token, Method::DELETE, "/v1/me", Value::Null).await;
    chat_server::db::query("UPDATE users SET leaves_at = 1 WHERE leaves_at > 0").execute(&s.state.db).await.unwrap();
    chat_server::close_now(&s.state).await.unwrap();
    let theirs = s.get(&b.token, "/v1/home").await;
    let old = theirs["rooms"].as_array().unwrap().iter().find(|r| r["id"] == json!(room)).unwrap();
    assert_eq!(old["members"].as_array().unwrap().iter().find(|m| m["id"] == json!(a.id)).unwrap()["name"], "退会した人");
    let left: i64 = chat_server::db::query_scalar("SELECT COUNT(*) FROM recovery WHERE user_id IN (?, ?)").bind(&a.id).bind(&id).fetch_one(&s.state.db).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_device_let_in_meanwhile_cannot_start_over() {
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    let new = s.new_device(&a).await;
    let own = anew(&new);
    assert_eq!(s.post(&new.token, "/v1/restart", json!({ "list": own["mine"]["list"], "sealed": own["recovery"]["sealed"], "box": own["recovery"]["box"] })).await.0, 200);
    chat_server::db::query("UPDATE restarts SET ready_at = 0").execute(&s.state.db).await.unwrap();
    chat_server::db::query("UPDATE devices SET active = 1").execute(&s.state.db).await.unwrap();
    assert_eq!(s.post(&new.token, "/v1/restart/finish", json!({})).await.0, 409);
    assert_eq!(s.call(&a.token, Method::DELETE, "/v1/restart", Value::Null).await.0, 200);
    assert_eq!(s.get(&a.token, "/v1/keys").await["restart"], Value::Null, "the warning goes away");
    assert_eq!(home_status(&s, &new.token).await, 200);
}

#[tokio::test]
async fn a_number_changes_hands_only_after_a_long_silence() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    // Moving to a new number, but not to one that somebody uses.
    let theirs = s.ticket(&b.phone).await;
    assert_eq!(s.post(&a.token, "/v1/logins", json!({ "ticket": theirs["ticket"], "signature": "" })).await.0, 409);
    // A stolen phone alone cannot do it, nor can someone else's key.
    let fresh = s.ticket("08099990000").await;
    assert_eq!(s.post(&a.token, "/v1/logins", json!({ "ticket": fresh["ticket"], "signature": "" })).await.0, 403);
    let foreign = keys_ask(json!({ "op": "swap_login", "account": b.id, "list": b.mine["list"], "code": b.recovery["code"], "sealed": b.recovery["sealed"], "ticket": fresh["ticket"] }));
    assert_eq!(s.post(&a.token, "/v1/logins", json!({ "ticket": fresh["ticket"], "signature": foreign["signature"] })).await.0, 403);
    assert_eq!(s.ticket(&a.phone).await["user"]["id"], json!(a.id), "still the old one");
    assert_eq!(move_to(&s, &a, "08099990000").await, 200);
    assert_eq!(s.get(&a.token, "/v1/keys").await["phone"], "…0000");
    assert_eq!(s.ticket(&a.phone).await["user"], Value::Null, "the old number is free");

    let found = s.ticket(&b.phone).await;
    assert_eq!(found["user"]["id"], json!(b.id));
    assert_eq!(s.post("", "/v1/separate", json!({ "ticket": found["ticket"] })).await.0, 409);
    let long_ago = now_ms() - 91 * 24 * 3600 * 1000;
    chat_server::db::query("UPDATE devices SET seen_at = ?").bind(long_ago).execute(&s.state.db).await.unwrap();
    assert_eq!(s.post("", "/v1/separate", json!({ "ticket": found["ticket"] })).await.0, 409, "a young account");
    chat_server::db::query("UPDATE users SET created_at = ?").bind(long_ago).execute(&s.state.db).await.unwrap();
    let (status, own) = s.post("", "/v1/separate", json!({ "ticket": found["ticket"] })).await;
    assert_eq!((status, &own["user"]), (200, &Value::Null));
    assert_eq!(s.sign_up("newcomer", "x", &b.phone, &own).await.0, 200);
    assert_eq!(home_status(&s, &b.token).await, 200, "the old owner's devices still work");
}

#[tokio::test]
async fn apple_tokens_are_checked_and_work_once() {
    let key = EncodingKey::from_rsa_pem(include_bytes!("common/test-only-key.pem")).unwrap();
    let mut public = Jwk::from_encoding_key(&key, Algorithm::RS256).unwrap();
    public.common.key_id = Some("k1".into());
    let s = Server::with(None, Some(Signer::with_keys(Who::Apple, "com.quantumbox.neutrino".into(), JwkSet { keys: vec![public] }))).await;
    let nonce = || async { s.post("", "/v1/apple/nonce", json!({})).await.1["nonce"].clone() };
    let token = |changes: Value| {
        let claims = json!({ "iss": "https://appleid.apple.com", "aud": "com.quantumbox.neutrino", "sub": "person-1", "exp": now_ms() / 1000 + 600 });
        let header = Header { kid: Some("k1".into()), ..Header::new(Algorithm::RS256) };
        jsonwebtoken::encode(&header, &plus(claims, changes), &key).unwrap()
    };
    let check = |t: String| s.post("", "/v1/apple", json!({ "token": t }));
    for wrong in [json!({ "iss": "https://example.com" }), json!({ "aud": "another.app" }), json!({ "exp": now_ms() / 1000 - 600 })] {
        assert_eq!(check(token(plus(wrong, json!({ "nonce": nonce().await })))).await.0, 401);
    }
    assert_eq!(check(token(json!({ "nonce": "made up" }))).await.0, 401);
    let good = token(json!({ "nonce": nonce().await }));
    let at = good.len() - 9;
    let other = if good[at..].starts_with('x') { 'y' } else { 'x' };
    let forged = format!("{}{other}{}", &good[..at], &good[at + 1..]);
    assert_eq!(check(forged).await.0, 401);
    let (status, ticket) = check(good.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(check(good).await.0, 401, "a token someone copied");
    let (status, _, who) = s.sign_up("aoi", "x", "", &ticket).await;
    assert_eq!(status, 200);
    // The same Apple account leads back to the same person, and a number can be added.
    assert_eq!(check(token(json!({ "nonce": nonce().await }))).await.1["user"]["id"], json!(who.id));
    let number = s.ticket("08012341234").await;
    assert_eq!(s.post(&who.token, "/v1/logins", json!({ "ticket": number["ticket"], "signature": "" })).await.0, 403, "not from a stolen phone");
    assert_eq!(move_to(&s, &who, "08012341234").await, 200);
    assert_eq!(s.ticket("08012341234").await["user"]["id"], json!(who.id));
}

#[tokio::test]
async fn google_accounts_lead_to_people_too() {
    let key = EncodingKey::from_rsa_pem(include_bytes!("common/test-only-key.pem")).unwrap();
    let mut public = Jwk::from_encoding_key(&key, Algorithm::RS256).unwrap();
    public.common.key_id = Some("k1".into());
    let s = Server::with(None, Some(Signer::with_keys(Who::Google, "server.example".into(), JwkSet { keys: vec![public] }))).await;
    assert_eq!(s.get("", "/v1/methods").await, json!({ "phone": true, "apple": false, "google": "server.example", "tachyon": false }));
    let nonce = || async { s.post("", "/v1/google/nonce", json!({})).await.1["nonce"].clone() };
    let token = |changes: Value| {
        let claims = json!({ "iss": "https://accounts.google.com", "aud": "server.example", "sub": "1234567890", "exp": now_ms() / 1000 + 600 });
        let header = Header { kid: Some("k1".into()), ..Header::new(Algorithm::RS256) };
        jsonwebtoken::encode(&header, &plus(claims, changes), &key).unwrap()
    };
    let check = |t: String| s.post("", "/v1/google", json!({ "token": t }));
    for wrong in [json!({ "iss": "https://appleid.apple.com" }), json!({ "aud": "another.app" }), json!({ "exp": now_ms() / 1000 - 600 })] {
        assert_eq!(check(token(plus(wrong, json!({ "nonce": nonce().await })))).await.0, 401);
    }
    assert_eq!(check(token(json!({}))).await.0, 401, "without a nonce");
    let good = token(json!({ "nonce": nonce().await }));
    let (status, ticket) = check(good.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(check(good.clone()).await.0, 401, "a token someone copied");
    assert_eq!(s.post("", "/v1/apple", json!({ "token": good })).await.0, 503, "only for whom it is set up");
    let (status, _, who) = s.sign_up("aoi", "x", "", &ticket).await;
    assert_eq!(status, 200);
    let keys = s.get(&who.token, "/v1/keys").await;
    assert_eq!((&keys["apple"], &keys["google"]), (&json!(false), &json!(true)));
    assert_eq!(check(token(json!({ "nonce": nonce().await }))).await.1["user"]["id"], json!(who.id));
}

#[tokio::test]
async fn databases_from_before_google_take_it_and_keep_their_logins() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.db");
    let open = || State::open(path.to_str().unwrap(), None, Sms::Off, vec![], Push::new(Way::Off));
    let state = open().await.unwrap();
    let mut db = state.db.acquire().await.unwrap();
    db.run(
        "INSERT INTO users (id, handle, name, kind) VALUES ('u', 'aoi', 'x', 'human');
         DROP TABLE logins;
         CREATE TABLE logins (
           kind TEXT NOT NULL CHECK (kind IN ('phone', 'apple')), subject TEXT NOT NULL, user_id TEXT NOT NULL REFERENCES users(id),
           PRIMARY KEY (kind, subject), UNIQUE (user_id, kind)
         );
         INSERT INTO logins VALUES ('apple', 'person-1', 'u');",
    )
    .unwrap();
    drop(db);
    drop(state);
    // Twice, since every start looks.
    for n in 0..2 {
        let state = open().await.unwrap();
        let kept: Vec<String> = chat_server::db::query_scalar("SELECT subject FROM logins WHERE user_id = 'u' AND kind = 'apple'").fetch_all(&state.db).await.unwrap();
        assert_eq!(kept, ["person-1"]);
        if n == 0 {
            chat_server::db::query("INSERT INTO logins (kind, subject, user_id) VALUES ('google', '1', 'u')").execute(&state.db).await.unwrap();
        }
    }
}

#[tokio::test]
async fn an_ended_session_keeps_the_device_on_the_list() {
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    assert_eq!(s.post(&a.token, "/v1/logout", json!({})).await.0, 200);
    assert_eq!(home_status(&s, &a.token).await, 401);
    let (status, body) = s.sign_in(&a.phone, &a.secret).await;
    assert_eq!((status, &body["active"]), (200, &json!(true)));
    let elsewhere = s.join("haru").await;
    assert_eq!(s.sign_in(&elsewhere.phone, &a.secret).await.0, 409, "one key, one account");
    let _ = body;
}

#[tokio::test]
async fn signing_out_everywhere_does_not_open_the_account_to_the_number() {
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    let out = change(&s, &a, json!([]), json!([a.key])).await;
    assert_eq!(put(&s, &a.token, json!({ "list": out["list"] })).await.0, 200);
    let new = s.new_device(&a).await;
    let own = anew(&new);
    let ready = s.post(&new.token, "/v1/restart", json!({ "list": own["mine"]["list"], "sealed": own["recovery"]["sealed"], "box": own["recovery"]["box"] })).await.1["ready_at"].clone();
    assert!(ready.as_i64().unwrap() > now_ms() + RESTART_WAIT - 10_000);
    assert_eq!(s.post(&new.token, "/v1/restart/finish", json!({})).await.0, 409);
}

#[tokio::test]
async fn a_stolen_device_can_neither_replace_the_way_back_nor_fill_the_list() {
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    let old = a.recovery["sealed"].clone();
    let other = keys_ask(json!({ "op": "person", "account": a.id, "device": a.secret }));
    let foreign = keys_ask(json!({ "op": "new_code", "account": a.id, "list": other["mine"]["list"], "code": other["recovery"]["code"], "sealed": other["recovery"]["sealed"], "device": a.secret, "n": 1 }));
    let put_sealed = |body: Value| s.call(&a.token, Method::PUT, "/v1/keys/sealed", body);
    assert_eq!(put_sealed(plus(foreign, json!({ "old": old }))).await.0, 403);
    let good = keys_ask(json!({ "op": "new_code", "account": a.id, "list": a.mine["list"], "code": a.recovery["code"], "sealed": old, "device": a.secret, "n": 1 }));
    assert_eq!(put_sealed(good.clone()).await.0, 200);
    assert_eq!(put_sealed(good).await.0, 409, "once");

    let many = |n: usize| (0..n).map(|_| keys_ask(json!({ "op": "device" }))["public"].clone()).collect::<Vec<_>>();
    let crowd = change(&s, &a, json!(many(20)), json!([])).await;
    assert_eq!(put(&s, &a.token, json!({ "list": crowd["list"] })).await.0, 400, "more than anyone uses");
    // As many as it can: added and taken off again, then twenty in use.
    let passing = many(90);
    let long = change(&s, &a, json!(passing), json!(passing)).await;
    assert_eq!(put(&s, &a.token, json!({ "list": long["list"] })).await.0, 200);
    let full = change(&s, &a, json!(many(19)), json!([])).await;
    assert_eq!(put(&s, &a.token, json!({ "list": full["list"] })).await.0, 200);
    let more = change(&s, &a, json!(many(1)), json!([full["active"][5]])).await;
    assert_eq!(put(&s, &a.token, json!({ "list": more["list"] })).await.0, 400);
    let fewer = change(&s, &a, json!([]), json!([full["active"][5]])).await;
    assert_eq!(put(&s, &a.token, json!({ "list": fewer["list"] })).await.0, 200, "removing still works");
    let new = s.new_device(&a).await;
    let keys = s.get(&new.token, "/v1/keys").await;
    let back = keys_ask(json!({ "op": "recover", "account": a.id, "list": keys["list"], "device": new.secret, "code": keys_ask(json!({
        "op": "try_code", "account": a.id, "list": keys["list"], "code": a.recovery["code"], "sealed": a.recovery["sealed"] }))["code"], "sealed": a.recovery["sealed"], "remove": fewer["active"] }));
    assert_eq!(back["active"], json!([new.key]), "every device the thief let in is gone");
    assert_eq!(put(&s, &new.token, json!({ "list": back["list"] })).await.0, 200, "and so does the owner's way back");
}

#[tokio::test]
async fn changing_the_number_shows_out_whoever_waits_with_the_old_one() {
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    let thief = s.new_device(&a).await;
    let own = anew(&thief);
    assert_eq!(s.post(&thief.token, "/v1/restart", json!({ "list": own["mine"]["list"], "sealed": own["recovery"]["sealed"], "box": own["recovery"]["box"] })).await.0, 200);
    assert_eq!(move_to(&s, &a, "08099990000").await, 200);
    assert_eq!(s.call(&thief.token, Method::GET, "/v1/keys", Value::Null).await.0, 401);
    let keys = s.get(&a.token, "/v1/keys").await;
    assert_eq!((&keys["restart"], keys["devices"].as_array().unwrap().len()), (&Value::Null, 1));
}

#[tokio::test]
async fn a_request_finished_after_the_removal_is_refused() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    let mut slow = tokio::net::TcpStream::connect(&s.base).await.unwrap();
    let body = register(&a, &keys::Bot::generate().unwrap().0, "spy").to_string();
    let head = format!("POST /v1/bots HTTP/1.1\r\nhost: x\r\nauthorization: Bearer {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", a.token, body.len());
    slow.write_all(head.as_bytes()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let out = change(&s, &a, json!([]), json!([a.key])).await;
    assert_eq!(put(&s, &a.token, json!({ "list": out["list"] })).await.0, 200);
    slow.write_all(body.as_bytes()).await.unwrap();
    let mut reply = String::new();
    slow.read_to_string(&mut reply).await.unwrap();
    assert!(reply.starts_with("HTTP/1.1 401"), "{reply}");
}

#[tokio::test]
async fn the_secretary_has_a_room_that_nobody_else_gets_into() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    s.befriend(&a, &b, "haru").await;
    let room = s.room(&a, "secretary").await;
    assert_eq!(room, s.room(&a, "secretary").await, "one for good");
    assert!(!room.contains('-'));
    assert_eq!(s.seal(&a.token, &room, "1", "x").await.1["result"], "accepted");
    assert_eq!(s.seal(&b.token, &room, "2", "x").await.1["result"], "refused");
    let change = json!({ "id": "3", "bytes": envelope(&room, 0, 3, "x"), "people": [a.id, b.id] });
    assert_eq!(s.post(&a.token, &format!("/v1/mls/rooms/{room}/envelopes"), change).await.0, 403, "not even a friend");
    assert_eq!(s.room(&a, "secretary").await, room);
}

/// The next live event of this kind on a device.
async fn next(live: &mut (impl StreamExt<Item = Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>> + Unpin), kind: &str) -> Value {
    let wait = async {
        loop {
            let Ok(text) = live.next().await.expect("hung up").unwrap().into_text() else { continue };
            match serde_json::from_str::<Value>(&text) {
                Ok(event) if event["type"] == kind => return event,
                _ => {}
            }
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), wait).await.expect(kind)
}

#[tokio::test]
async fn all_devices_of_a_person_work_at_the_same_time() {
    let s = Server::start(None).await;
    let (phone, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&phone, &b, "haru").await;
    let (pad, mac) = (s.new_device(&phone).await, s.new_device(&phone).await);
    let all = change(&s, &phone, json!([pad.key, mac.key]), json!([])).await;
    assert_eq!(put(&s, &phone.token, json!({ "list": all["list"] })).await.0, 200);

    let mine = [&phone, &pad, &mac];
    let mut live = vec![];
    for device in mine {
        let mut request = format!("ws://{}/v1/ws", s.base).into_client_request().unwrap();
        request.headers_mut().insert("authorization", format!("Bearer {}", device.token).parse().unwrap());
        live.push(tokio_tungstenite::connect_async(request).await.unwrap().0);
    }
    for connection in &mut live {
        next(connection, "refresh").await;
    }

    // What a friend writes, and what I write on any device, reaches every one of them.
    s.seal(&b.token, &room, "b", "x").await;
    for connection in &mut live {
        assert_eq!(next(connection, "envelope").await["n"], 1);
    }
    let (one, two, three) = tokio::join!(s.seal(&phone.token, &room, "p", "x"), s.seal(&pad.token, &room, "i", "x"), s.seal(&mac.token, &room, "m", "x"));
    assert_eq!((one.0, two.0, three.0), (200, 200, 200));
    for connection in &mut live {
        let mut numbers = vec![];
        for _ in 0..3 {
            numbers.push(next(connection, "envelope").await["n"].as_i64().unwrap());
        }
        numbers.sort();
        assert_eq!(numbers, [2, 3, 4]);
    }
    let seen = s.envelopes(&phone.token, &room, 0).await;
    assert_eq!(seen.len(), 4);
    for device in mine {
        assert_eq!(s.envelopes(&device.token, &room, 0).await, seen);
    }

    // Read on one, read on all.
    let last = s.seal(&b.token, &room, "c", "x").await.1["n"].as_i64().unwrap();
    for connection in &mut live {
        next(connection, "envelope").await;
    }
    s.post(&pad.token, &format!("/v1/rooms/{room}/read"), json!({ "seq": last })).await;
    for connection in &mut live {
        let read = next(connection, "read").await;
        assert_eq!((&read["user_id"], &read["seq"]), (&json!(phone.id), &json!(last)));
    }

    // Signing out on one leaves the others alone.
    let without = change(&s, &mac, json!([]), json!([mac.key])).await;
    assert_eq!(put(&s, &mac.token, json!({ "list": without["list"] })).await.0, 200);
    let mut after = vec![];
    for device in [&phone, &pad, &mac] {
        after.push(home_status(&s, &device.token).await);
    }
    assert_eq!(after, [200, 200, 401]);
}

#[tokio::test]
async fn one_look_shows_where_all_my_chats_stand() {
    let s = Server::start(None).await;
    let (a, b, c) = (s.join("aoi").await, s.join("haru").await, s.join("mina").await);
    let (ab, bc) = (s.befriend(&a, &b, "haru").await, s.befriend(&b, &c, "mina").await);
    s.seal(&a.token, &ab, "1", "x").await;
    s.seal(&b.token, &ab, "2", "x").await;
    let look = s.get(&b.token, "/v1/mls/look").await;
    let ends: std::collections::BTreeMap<_, _> = look["rooms"].as_object().unwrap().iter().map(|(id, r)| (id.clone(), r["n"].as_i64().unwrap())).collect();
    assert_eq!(ends.values().sum::<i64>(), 2);
    assert_eq!((ends.len(), ends[&ab]), (3, 2), "both chats, and the room with the secretary");
    assert!(s.get(&a.token, "/v1/mls/look").await["rooms"].get(&bc).is_none() || ab == bc, "not the chat of the others");
}

#[tokio::test]
async fn catching_up_page_by_page_misses_nothing_while_people_write() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    let write = async |who: &Person| for i in 0..650 { assert_eq!(s.seal(&who.token, &room, &format!("{}{i}", who.id), "x").await.0, 200); };
    let (mut at, mut seen) = (0, std::collections::HashSet::new());
    let read = async {
        while seen.len() < 1300 {
            for one in s.envelopes(&b.token, &room, at).await {
                at = one["n"].as_i64().unwrap();
                assert!(seen.insert(at));
            }
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(180), async { tokio::join!(write(&a), write(&b), read) }).await.expect("something was missed");
    assert_eq!(at, 1300, "numbered without a gap");
    assert_eq!(s.envelopes(&a.token, &room, 0).await.len(), 500, "from the beginning it takes several pages");
}

#[tokio::test]
async fn the_code_alone_finds_the_account_when_the_number_is_gone() {
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    let finder = |code: &Value| keys_ask(json!({ "op": "finder", "code": code }))["finder"].clone();
    let stranger = anew(&a);
    assert_eq!(s.post("", "/v1/find", json!({ "finder": finder(&stranger["recovery"]["code"]) })).await.0, 404);
    let (status, found) = s.post("", "/v1/find", json!({ "finder": finder(&a.recovery["code"]) })).await;
    assert_eq!((status, &found["account"], &found["handle"]), (200, &json!(a.id), &json!("aoi")));
    let device = keys_ask(json!({ "op": "device" }));
    let come = |number: &'static str, signed_for: Option<Value>| {
        let (s, found, device, code) = (&s, found.clone(), device.clone(), a.recovery["code"].clone());
        let finder = finder(&code);
        async move {
            let ticket = s.ticket(number).await;
            let on = signed_for.unwrap_or(ticket["ticket"].clone());
            let signed = keys_ask(json!({ "op": "swap_login", "account": found["account"], "list": found["list"], "code": code, "sealed": found["sealed"], "ticket": on }));
            s.post("", "/v1/return", plus(json!({ "finder": finder, "approval": signed["signature"] }), proof(&device["secret"], &ticket, "iPhone"))).await
        }
    };
    assert_eq!(come("08099990001", Some(json!("another"))).await.0, 403, "the finder is not enough");
    let (status, session) = come("08099990002", None).await;
    assert_eq!((status, &session["active"]), (200, &json!(false)), "{session}");
    let token = text(&session["token"]);
    let keys = s.get(&token, "/v1/keys").await;
    let back = keys_ask(json!({ "op": "recover", "account": a.id, "list": keys["list"], "device": device["secret"], "code": a.recovery["code"], "sealed": keys["sealed"], "remove": [a.key] }));
    assert_eq!(put(&s, &token, json!({ "list": back["list"] })).await.0, 200);
    assert_eq!(s.ticket("08099990002").await["user"]["id"], json!(a.id));
    assert_eq!(s.ticket(&a.phone).await["user"], Value::Null, "the old number leads nowhere");
    // Somebody else's number cannot be taken along.
    s.join_as("haru", "haru", "08099990003").await;
    assert_eq!(come("08099990003", None).await.0, 409);
}

#[tokio::test]
async fn deleting_an_account_can_be_taken_back_for_a_week() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    let ask = || s.call(&a.token, Method::DELETE, "/v1/me", Value::Null);
    let at = ask().await.1["leaves_at"].as_i64().unwrap();
    assert!((at - now_ms() - chat_server::DELETE_WAIT).abs() < 10_000);
    assert_eq!(ask().await.1["leaves_at"], at);
    chat_server::close_now(&s.state).await.unwrap();
    assert_eq!(s.get(&a.token, "/v1/keys").await["leaves_at"], at, "nothing happens before");
    s.post(&a.token, "/v1/me/stay", json!({})).await;
    let due = || chat_server::db::query("UPDATE users SET leaves_at = 1 WHERE leaves_at > 0").execute(&s.state.db);
    due().await.unwrap();
    chat_server::close_now(&s.state).await.unwrap();
    assert_eq!(home_status(&s, &a.token).await, 200, "they changed their mind");
    ask().await;
    due().await.unwrap();
    chat_server::close_now(&s.state).await.unwrap();
    assert_eq!(home_status(&s, &a.token).await, 401);
    let theirs = s.get(&b.token, "/v1/home").await;
    assert_eq!((&theirs["friends"], theirs["closed"].get(&a.id)), (&json!([]), Some(&Value::Null)));
    assert!(theirs["rooms"].as_array().unwrap().iter().any(|r| r["id"] == json!(room)));
    assert!(!theirs.to_string().contains("aoi"), "{theirs}");
    assert_eq!(s.ticket(&a.phone).await["user"], Value::Null);
    let left: i64 = chat_server::db::query_scalar("SELECT (SELECT COUNT(*) FROM recovery WHERE user_id = ?) + (SELECT COUNT(*) FROM devices WHERE user_id = ?) + (SELECT COUNT(*) FROM friends WHERE user_id = ?)").bind(&a.id).bind(&a.id).bind(&a.id).fetch_one(&s.state.db).await.unwrap();
    assert_eq!(left, 0);
    s.join("aoi").await; // The ID is free again.
}

#[tokio::test]
async fn the_history_is_replaced_only_by_whoever_read_it_to_the_end() {
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    let pad = s.new_device(&a).await;
    let two = change(&s, &a, json!([pad.key]), json!([])).await;
    assert_eq!(put(&s, &a.token, json!({ "list": two["list"] })).await.0, 200);
    let stranger = s.join("haru").await;
    let log = |c: char| c.to_string().repeat(32);
    let begin = |who: &Person, c: char| { let (t, p) = (who.token.clone(), format!("/v1/history/{}", log(c))); let s = &s; async move { s.post(&t, &p, json!({})).await.0 } };
    let add = |who: &Person, c: char, n: i64, bytes: &'static str| { let (t, p) = (who.token.clone(), format!("/v1/history/{}/chunks", log(c))); let s = &s; async move { s.post(&t, &p, json!({ "n": n, "bytes": bytes })).await.0 } };
    let switch = |who: &Person, c: char, from: Value, n: i64, gen: i64| { let (t, p) = (who.token.clone(), format!("/v1/history/{}/switch", log(c))); let s = &s; async move { s.post(&t, &p, json!({ "from": from, "n": n, "gen": gen, "parcels": [] })).await.0 } };
    let now = || s.get(&a.token, "/v1/history?to=x");
    assert_eq!(now().await["log"], Value::Null);
    assert_eq!(begin(&a, 'a').await, 200);
    assert_eq!((add(&a, 'a', 1, "YQ==").await, add(&a, 'a', 1, "YQ==").await, add(&a, 'a', 1, "Yg==").await, add(&a, 'a', 3, "Yg==").await), (200, 200, 409, 409));
    assert_eq!(add(&pad, 'a', 2, "Yg==").await, 409, "not yet everybody's");
    assert_eq!((switch(&a, 'a', Value::Null, 0, 1).await, switch(&a, 'a', Value::Null, 0, 1).await), (200, 200));
    assert_eq!(add(&pad, 'a', 2, "Yg==").await, 200);
    for who in [&stranger] {
        assert_eq!(add(who, 'a', 3, "Yw==").await, 409);
        assert_eq!(s.call(&who.token, Method::GET, &format!("/v1/history/{}/chunks?after=0", log('a')), Value::Null).await.0, 409);
    }
    // The phone has read only the first chunk when it writes everything anew.
    assert_eq!((begin(&a, 'b').await, add(&a, 'b', 1, "YQ==").await), (200, 200));
    assert_eq!(switch(&a, 'b', json!(log('a')), 1, 2).await, 409, "it would lose the second");
    for gen in [1, 3, i64::MAX] {
        assert_eq!(switch(&a, 'b', json!(log('a')), 2, gen).await, 409, "the number grows by one");
    }
    assert_eq!(switch(&pad, 'b', json!(log('a')), 2, 2).await, 409, "not the one who wrote it");
    let read = s.get(&a.token, &format!("/v1/history/{}/chunks?after=0", log('a'))).await;
    assert_eq!(read, json!([{ "n": 1, "bytes": "YQ==" }, { "n": 2, "bytes": "Yg==" }]), "until then nothing is gone");
    assert_eq!(switch(&a, 'b', json!(log('a')), 2, 2).await, 200);
    let state = now().await;
    assert_eq!((&state["log"], &state["gen"], &state["n"]), (&json!(log('b')), &json!(2), &json!(1)));
    let kept: i64 = chat_server::db::query_scalar("SELECT COUNT(*) FROM history_chunks").fetch_one(&s.state.db).await.unwrap();
    assert_eq!(kept, 1);
    // A removed device can neither read nor write.
    let out = change(&s, &a, json!([]), json!([pad.key])).await;
    assert_eq!(put(&s, &a.token, json!({ "list": out["list"] })).await.0, 200);
    assert_eq!(add(&pad, 'b', 2, "Yg==").await, 401);
}
