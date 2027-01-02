mod common;

use std::{io::Write, process::{Command, Stdio}, sync::{Arc, Mutex}, time::Duration};

use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit};
use base64::{prelude::BASE64_STANDARD, Engine};
use chat_server::{Apns, Fcm, Sent, Service, Way};
use common::{keys_ask, Person, Server};
use reqwest::Method;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const KEY: &str = "0707070707070707070707070707070707070707070707070707070707070707";

async fn register(s: &Server, who: &Person, token: &str) {
    let (status, body) = s.call(&who.token, Method::PUT, "/v1/push", json!({ "token": token, "key": KEY })).await;
    assert_eq!(status, 200, "{body}");
}

/// Everything sent since the last call, after giving it time to happen.
async fn sent(s: &Server) -> Vec<Sent> {
    tokio::time::sleep(Duration::from_millis(250)).await;
    let Way::Memory(all) = &s.state.push.way else { panic!() };
    std::mem::take(&mut all.lock().unwrap())
}

fn open(sent: &Sent) -> Value {
    let all = BASE64_STANDARD.decode(sent.payload["m"].as_str().unwrap()).unwrap();
    let nonce: [u8; 12] = all[..12].try_into().unwrap();
    let note = Aes256Gcm::new_from_slice(&[7; 32]).unwrap().decrypt(&nonce.into(), &all[12..]).unwrap();
    serde_json::from_slice(&note).unwrap()
}

async fn change(s: &Server, by: &Person, add: Value, remove: Value) {
    let list = &s.get(&by.token, "/v1/keys").await["list"];
    let changed = keys_ask(json!({ "op": "change", "account": by.id, "pin": by.mine["pin"], "list": list, "device": by.secret, "add": add, "remove": remove }));
    let (status, body) = s.call(&by.token, Method::PUT, "/v1/keys/list", json!({ "list": changed["list"] })).await;
    assert_eq!(status, 200, "{body}");
}

async fn second_device(s: &Server, owner: &Person) -> Person {
    let new = s.new_device(owner).await;
    change(s, owner, json!([new.key]), json!([])).await;
    new
}

#[tokio::test]
async fn a_message_rings_and_apple_learns_nothing() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    register(&s, &a, "aaaaaaaa01").await;
    register(&s, &b, "BBBBBBBB01").await;
    let n = s.seal(&a.token, &room, "m1", "x").await.1["n"].clone();
    let first = sent(&s).await;
    assert_eq!(first.len(), 1, "not the sender");
    assert_eq!((first[0].token.as_str(), first[0].kind), ("bbbbbbbb01", "alert"));
    assert_eq!(open(&first[0]), json!({ "kind": "message", "room": room, "n": n, "unread": 1 }));
    let outside = first[0].payload.to_string();
    for secret in [&room, &a.id, &b.id, "aoi"] {
        assert!(!outside.contains(secret), "{outside}");
    }
    // The same send again is no second message.
    s.seal(&a.token, &room, "m1", "x").await;
    assert_eq!(sent(&s).await, []);
    // Something nobody has to look at.
    let quiet = json!({ "id": "q", "bytes": common::envelope(&room, 0, 1, "q"), "notify": false });
    assert_eq!(s.post(&a.token, &format!("/v1/mls/rooms/{room}/envelopes"), quiet).await.1["result"], "accepted");
    assert_eq!(sent(&s).await, []);
    for i in 0..12 {
        s.seal(&a.token, &room, &format!("n{i}"), "x").await;
    }
    let more = sent(&s).await;
    assert_eq!(more.len(), 12);
    assert!(more.iter().all(|m| m.payload.to_string().len() == outside.len()), "always the same length");
}

#[tokio::test]
async fn a_muted_chat_neither_rings_nor_counts() {
    let s = Server::start(None).await;
    let (a, b, c) = (s.join("aoi").await, s.join("haru").await, s.join("mina").await);
    let quiet = s.befriend(&a, &b, "haru").await;
    let loud = s.befriend(&c, &b, "haru").await;
    register(&s, &b, "bbbbbbbb01").await;
    let mute = format!("/v1/rooms/{quiet}/mute");
    assert_eq!(s.call(&c.token, Method::PUT, &mute, Value::Null).await.0, 404, "not in there");
    assert_eq!(s.call(&b.token, Method::PUT, &mute, Value::Null).await.0, 200);
    s.seal(&a.token, &quiet, "m1", "x").await;
    assert_eq!(sent(&s).await, []);
    let home = s.get(&b.token, "/v1/home").await;
    let found = home["rooms"].as_array().unwrap().iter().find(|r| r["id"] == json!(quiet)).unwrap();
    assert_eq!((&found["muted"], &found["unread"]), (&json!(true), &json!(1)));
    s.seal(&c.token, &loud, "m1", "x").await;
    assert_eq!(open(&sent(&s).await[0])["unread"], 1);
    assert_eq!(s.call(&b.token, Method::DELETE, &mute, Value::Null).await.0, 200);
    s.seal(&a.token, &quiet, "m2", "x").await;
    assert_eq!(open(&sent(&s).await[0])["unread"], 3);
}

#[tokio::test]
async fn whoever_is_looking_is_not_rung_and_reading_clears_the_others() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    let pad = second_device(&s, &b).await;
    register(&s, &b, "bbbbbbbb01").await;
    register(&s, &pad, "bbbbbbbb02").await;
    let place = format!("/v1/rooms/{room}/read");

    let n = s.seal(&a.token, &room, "m1", "x").await.1["n"].clone();
    assert_eq!(sent(&s).await.len(), 2);
    s.post(&b.token, &place, json!({ "seq": n })).await;
    let cleared = sent(&s).await;
    assert_eq!(cleared.len(), 1, "only the other device");
    assert_eq!((cleared[0].token.as_str(), cleared[0].kind), ("bbbbbbbb02", "background"));
    assert_eq!(open(&cleared[0]), json!({ "kind": "read", "room": room, "n": n, "unread": 0 }));
    assert_eq!(cleared[0].payload["aps"], json!({ "content-available": 1 }), "nothing to see or hear");

    let mut request = format!("ws://{}/v1/ws", s.base).into_client_request().unwrap();
    request.headers_mut().insert("authorization", format!("Bearer {}", b.token).parse().unwrap());
    let (live, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    let n = s.seal(&a.token, &room, "m2", "x").await.1["n"].clone();
    s.post(&b.token, &place, json!({ "seq": n })).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(sent(&s).await, [], "read in time");
    s.seal(&a.token, &room, "m3", "x").await;
    assert_eq!(sent(&s).await, [], "still waiting");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(sent(&s).await.len(), 2, "connected, but not looking");
    drop(live);
}

#[tokio::test]
async fn a_phone_rings_only_for_whoever_uses_it() {
    let s = Server::start(None).await;
    let (a, b, c) = (s.join("aoi").await, s.join("haru").await, s.join("mina").await);
    let room = s.befriend(&a, &b, "haru").await;
    s.befriend(&a, &c, "mina").await;
    let other = s.room(&c, "direct").await;
    assert_ne!(room, other);
    register(&s, &b, "bbbbbbbb01").await;
    // The same phone, used by somebody else now.
    register(&s, &c, "bbbbbbbb01").await;
    s.seal(&a.token, &room, "m1", "x").await;
    assert_eq!(sent(&s).await, []);
    s.seal(&a.token, &other, "m1", "x").await;
    assert_eq!(sent(&s).await.len(), 1);
    // Signed out.
    s.post(&c.token, "/v1/logout", json!({})).await;
    s.seal(&a.token, &other, "m2", "x").await;
    assert_eq!(sent(&s).await, []);
    // Removed.
    let pad = second_device(&s, &b).await;
    register(&s, &pad, "bbbbbbbb02").await;
    s.seal(&a.token, &room, "m2", "x").await;
    assert_eq!(sent(&s).await.len(), 1);
    change(&s, &b, json!([]), json!([pad.key])).await;
    s.seal(&a.token, &room, "m3", "x").await;
    assert_eq!(sent(&s).await, []);
    for bad in [json!({ "token": "../../x/y", "key": KEY }), json!({ "token": "bbbbbbbb01", "key": "07" })] {
        assert_eq!(s.call(&b.token, Method::PUT, "/v1/push", bad).await.0, 400);
    }
}

#[tokio::test]
async fn dangers_to_the_account_ring_once_and_not_where_they_come_from() {
    let s = Server::start(None).await;
    let b = s.join("haru").await;
    let pad = second_device(&s, &b).await;
    register(&s, &b, "bbbbbbbb01").await;
    register(&s, &pad, "bbbbbbbb02").await;
    let new = s.new_device(&b).await;
    let rung = sent(&s).await;
    assert_eq!(rung.len(), 2);
    assert!(rung.iter().all(|r| r.payload["warning"] == "device" && r.payload.get("m").is_none()));
    s.sign_in(&b.phone, &new.secret).await;
    assert_eq!(sent(&s).await, [], "the same device again");
    let refused = s.call(&new.token, Method::PUT, "/v1/push", json!({ "token": "cccccccc01", "key": KEY })).await;
    assert_ne!(refused.0, 200, "not let in yet");

    s.call(&b.token, Method::DELETE, "/v1/me", Value::Null).await;
    let rung = sent(&s).await;
    assert_eq!(rung.iter().map(|r| (r.token.as_str(), &r.payload["warning"])).collect::<Vec<_>>(), [("bbbbbbbb02", &json!("deletion"))]);
    s.call(&b.token, Method::DELETE, "/v1/me", Value::Null).await;
    assert_eq!(sent(&s).await, [], "already known");
}

async fn register_for_calls(s: &Server, who: &Person, token: &str, calls: &str) {
    let (status, body) = s.call(&who.token, Method::PUT, "/v1/push", json!({ "token": token, "key": KEY, "calls": calls })).await;
    assert_eq!(status, 200, "{body}");
}

async fn live(s: &Server, who: &Person) -> impl Sized {
    let mut request = format!("ws://{}/v1/ws", s.base).into_client_request().unwrap();
    request.headers_mut().insert("authorization", format!("Bearer {}", who.token).parse().unwrap());
    tokio_tungstenite::connect_async(request).await.unwrap().0
}

fn kinds(sent: &[Sent]) -> Vec<(&str, &str)> {
    let mut all: Vec<_> = sent.iter().map(|s| (s.token.as_str(), s.kind)).collect();
    all.sort();
    all
}

#[tokio::test]
async fn a_call_rings_an_iphone_in_a_way_of_its_own() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    let pad = second_device(&s, &b).await;
    let phone = second_device(&s, &b).await;
    register_for_calls(&s, &b, "bbbbbbbb01", "CCCCCCCC01").await;
    // Not from Apple, and one of an app that does not know of this yet.
    register_android(&s, &pad, "android-phone").await;
    register(&s, &phone, "bbbbbbbb03").await;
    let place = format!("/v1/mls/rooms/{room}/envelopes");
    let id = "0123456789abcdef0123456789abcdef";
    let call = |name: &str, call: &str, notify: bool| json!({ "id": name, "bytes": common::envelope(&room, 0, 1, name), "notify": notify, "call": call });

    let n = s.post(&a.token, &place, call("c1", id, true)).await.1["n"].clone();
    let first = sent(&s).await;
    assert_eq!(kinds(&first), [("android-phone", "alert"), ("bbbbbbbb03", "alert"), ("cccccccc01", "voip")]);
    let ring = first.iter().find(|s| s.kind == "voip").unwrap();
    assert_eq!(open(ring), json!({ "kind": "call", "room": room, "n": n, "unread": 1, "call": id }));
    assert_eq!(ring.payload.as_object().unwrap().keys().collect::<Vec<_>>(), ["m"], "nothing else for Apple");
    // It did not connect, so it may be off: it hears of it as of any message.
    tokio::time::sleep(Duration::from_millis(700)).await;
    let later = sent(&s).await;
    assert_eq!(kinds(&later), [("bbbbbbbb01", "alert")]);
    assert_eq!(open(&later[0])["kind"], "message");

    // Connected, it is told at once all the same, and then it knows by itself.
    let socket = live(&s, &b).await;
    s.post(&a.token, &place, call("c2", id, true)).await;
    assert_eq!(kinds(&sent(&s).await), [("cccccccc01", "voip")]);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(kinds(&sent(&s).await), [("android-phone", "alert"), ("bbbbbbbb03", "alert")]);
    drop(socket);

    // An ordinary message is none.
    s.seal(&a.token, &room, "m1", "x").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(sent(&s).await.iter().all(|s| s.kind == "alert"));

    for bad in [call("c3", "0123", true), call("c3", &id.to_uppercase(), true), call("c3", id, false)] {
        assert_eq!(s.post(&a.token, &place, bad).await.0, 400);
    }
    assert_eq!(s.call(&b.token, Method::PUT, &format!("/v1/rooms/{room}/mute"), Value::Null).await.0, 200);
    s.post(&a.token, &place, call("c4", id, true)).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(sent(&s).await, [], "no notice, no call");
}

#[tokio::test]
async fn only_the_phone_of_now_rings_for_calls() {
    let s = Server::start(None).await;
    let (a, b, c) = (s.join("aoi").await, s.join("haru").await, s.join("mina").await);
    let room = s.befriend(&a, &b, "haru").await;
    let call = |name: &str| json!({ "id": name, "bytes": common::envelope(&room, 0, 1, name), "notify": true, "call": "0123456789abcdef0123456789abcdef" });
    let place = format!("/v1/mls/rooms/{room}/envelopes");
    register_for_calls(&s, &b, "bbbbbbbb01", "cccccccc01").await;
    // The same phone, used by somebody else now.
    register_for_calls(&s, &c, "bbbbbbbb01", "cccccccc01").await;
    s.post(&a.token, &place, call("c1")).await;
    assert_eq!(sent(&s).await, []);
    register_for_calls(&s, &b, "bbbbbbbb02", "cccccccc02").await;
    // Without it, calls are messages again.
    register(&s, &b, "bbbbbbbb02").await;
    s.post(&a.token, &place, call("c2")).await;
    assert_eq!(kinds(&sent(&s).await), [("bbbbbbbb02", "alert")]);
    register_for_calls(&s, &b, "bbbbbbbb02", "cccccccc02").await;
    s.post(&b.token, "/v1/logout", json!({})).await;
    s.post(&a.token, &place, call("c3")).await;
    assert_eq!(sent(&s).await, []);
    for bad in [json!({ "token": "bbbbbbbb01", "key": KEY, "calls": "../x/../y" }), json!({ "service": "google", "token": "android-phone", "key": KEY, "calls": "cccccccc01" })] {
        assert_eq!(s.call(&a.token, Method::PUT, "/v1/push", bad).await.0, 400);
    }
}

fn openssl(args: &[&str], input: &str) -> String {
    let mut run = Command::new("/usr/bin/openssl").args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    run.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    String::from_utf8(run.wait_with_output().unwrap().stdout).unwrap()
}

type Request = (String, axum::http::HeaderMap, Value, axum::http::Version);

#[tokio::test]
async fn apple_is_asked_as_it_wants_and_dead_tokens_are_dropped() {
    use axum::{body::Bytes, extract::Path, http::{HeaderMap, StatusCode, Version}, routing::post, Json, Router};
    let seen: Arc<Mutex<Vec<Request>>> = Arc::default();
    let log = seen.clone();
    let apple = Router::new().route("/3/device/{token}", post(move |Path(token): Path<String>, version: Version, headers: HeaderMap, body: Bytes| {
        let log = log.clone();
        async move {
            let mut log = log.lock().unwrap();
            let again = log.iter().filter(|r| r.0 == token).count() > 0;
            let answer = match token.as_str() {
                "dddddddd01" => (StatusCode::GONE, Json(json!({ "reason": "Unregistered", "timestamp": i64::MAX / 2 }))),
                // Said of a token from before the one in use now.
                "dddddddd02" => (StatusCode::GONE, Json(json!({ "reason": "Unregistered", "timestamp": 1 }))),
                "dddddddd03" if !again => (StatusCode::FORBIDDEN, Json(json!({ "reason": "ExpiredProviderToken" }))),
                "dddddddd04" => (StatusCode::BAD_REQUEST, Json(json!({ "reason": "BadDeviceToken" }))),
                "dddddddd05" => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "reason": "InternalServerError" }))),
                _ => (StatusCode::OK, Json(json!({}))),
            };
            log.push((token, headers, serde_json::from_slice(&body).unwrap(), version));
            answer
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, apple).await });
    let key = openssl(&["genpkey", "-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-256", "-pkeyopt", "ec_param_enc:named_curve"], "");
    let public = openssl(&["pkey", "-pubout"], &key);
    let apns = Apns::new(&host, "jp.example.app", "KEYID", "TEAMID", &key).unwrap();
    let s = Server::ringing(None, None, Way::Real { apple: Some(apns), google: None }).await;
    let a = s.join("aoi").await;
    for i in 1..=6 {
        let name = format!("friend{i}");
        let b = s.join(&name).await;
        s.befriend(&a, &b, &name).await;
        let room = s.room(&b, "direct").await;
        register(&s, &b, &format!("dddddddd0{i}")).await;
        s.seal(&a.token, &room, "m1", "x").await;
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
    let all = seen;
    let seen = all.lock().unwrap().clone();
    assert_eq!(seen.len(), 7, "one was tried again");
    for (_, headers, body, version) in &seen {
        assert_eq!(*version, Version::HTTP_2);
        assert_eq!((&headers["apns-topic"], &headers["apns-push-type"], &headers["apns-priority"]), (&"jp.example.app".parse().unwrap(), &"alert".parse().unwrap(), &"10".parse().unwrap()));
        assert_eq!(body["aps"]["mutable-content"], 1);
        let token = headers["authorization"].to_str().unwrap().strip_prefix("bearer ").unwrap();
        let mut check = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::ES256);
        check.required_spec_claims.clear();
        check.validate_exp = false;
        let read = jsonwebtoken::decode::<Value>(token, &jsonwebtoken::DecodingKey::from_ec_pem(public.as_bytes()).unwrap(), &check).unwrap();
        assert_eq!((read.header.kid.as_deref(), &read.claims["iss"]), (Some("KEYID"), &json!("TEAMID")));
    }
    let left: Vec<String> = chat_server::db::query_scalar("SELECT token FROM pushes ORDER BY token").fetch_all(&s.state.db).await.unwrap();
    assert_eq!(left, ["dddddddd02", "dddddddd03", "dddddddd05", "dddddddd06"]);

    // A call goes to another address, which may be dead by itself.
    let b = s.join("friend7").await;
    let room = s.befriend(&a, &b, "friend7").await;
    register_for_calls(&s, &b, "dddddddd07", "dddddddd04").await;
    let call = json!({ "id": "c", "bytes": common::envelope(&room, 0, 1, "c"), "notify": true, "call": "0123456789abcdef0123456789abcdef" });
    assert_eq!(s.post(&a.token, &format!("/v1/mls/rooms/{room}/envelopes"), call).await.0, 200);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let all = all.lock().unwrap()[7..].to_vec();
    assert_eq!(all.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["dddddddd04", "dddddddd07"]);
    let (ring, alert) = (&all[0].1, &all[1].1);
    assert_eq!((&ring["apns-topic"], &ring["apns-push-type"], &ring["apns-priority"]), (&"jp.example.app.voip".parse().unwrap(), &"voip".parse().unwrap(), &"10".parse().unwrap()));
    let until: i64 = ring["apns-expiration"].to_str().unwrap().parse().unwrap();
    assert!(until <= chat_server::now_ms() / 1000 + 30, "nobody rings for longer");
    assert!(ring.get("apns-collapse-id").is_none());
    assert_eq!((&alert["apns-topic"], &alert["apns-collapse-id"]), (&"jp.example.app".parse().unwrap(), &"0123456789abcdef0123456789abcdef".parse().unwrap()));
    assert_eq!(chat_server::db::query_scalar::<i64>("SELECT COUNT(*) FROM call_pushes").fetch_one(&s.state.db).await.unwrap(), 0);
    assert!(chat_server::db::query_scalar::<i64>("SELECT COUNT(*) FROM pushes WHERE token = 'dddddddd07'").fetch_one(&s.state.db).await.unwrap() == 1);
}

async fn register_android(s: &Server, who: &Person, id: &str) {
    let (status, body) = s.call(&who.token, Method::PUT, "/v1/push", json!({ "service": "google", "token": id, "key": KEY })).await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn an_android_phone_gets_only_what_it_can_open_itself() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    let pad = second_device(&s, &b).await;
    // Capital letters count in these.
    register_android(&s, &b, "cAbC-_dEfGhIjKlMnOpQrS").await;
    register(&s, &pad, "bbbbbbbb02").await;
    let n = s.seal(&a.token, &room, "m1", "x").await.1["n"].clone();
    let mut rung = sent(&s).await;
    rung.sort_by_key(|r| r.service == Service::Apple);
    assert_eq!(rung.len(), 2);
    assert_eq!((rung[0].service, rung[0].token.as_str(), rung[0].kind), (Service::Google, "cAbC-_dEfGhIjKlMnOpQrS", "alert"));
    assert_eq!(rung[0].payload.as_object().unwrap().keys().collect::<Vec<_>>(), ["m"]);
    assert_eq!(open(&rung[0]), json!({ "kind": "message", "room": room, "n": n, "unread": 1 }));
    assert!(rung[1].payload["aps"].is_object());
    s.post(&pad.token, &format!("/v1/rooms/{room}/read"), json!({ "seq": n })).await;
    let cleared = sent(&s).await;
    assert_eq!((cleared.len(), cleared[0].service, cleared[0].kind), (1, Service::Google, "background"));
    assert_eq!(cleared[0].payload.as_object().unwrap().keys().collect::<Vec<_>>(), ["m"]);
    assert_eq!(open(&cleared[0])["kind"], "read");
    s.call(&pad.token, Method::DELETE, "/v1/me", Value::Null).await;
    assert_eq!(sent(&s).await[0].payload, json!({ "warning": "deletion" }));
    for bad in ["short", "with a space in it", "a/../../path/of/another", ""] {
        assert_eq!(s.call(&b.token, Method::PUT, "/v1/push", json!({ "service": "google", "token": bad, "key": KEY })).await.0, 400, "{bad}");
    }
}

#[tokio::test]
async fn google_is_asked_as_it_wants_and_dead_addresses_are_dropped() {
    use axum::{extract::State, http::{HeaderMap, StatusCode}, routing::post, Form, Json, Router};
    #[derive(Clone, Default)]
    struct Google {
        signed: Arc<Mutex<Vec<Value>>>,
        seen: Arc<Mutex<Vec<(String, Value)>>>,
    }
    let refuse = |status: u16, code: &str| {
        let details = json!([{ "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError", "errorCode": code }]);
        (StatusCode::from_u16(status).unwrap(), Json(json!({ "error": { "code": status, "status": "ANY", "details": details } })))
    };
    let google = Google::default();
    let stand_in = Router::new()
        .route("/token", post(|State(g): State<Google>, Form(asked): Form<Value>| async move {
            let mut signed = g.signed.lock().unwrap();
            signed.push(asked);
            Json(json!({ "access_token": format!("pass{}", signed.len()), "expires_in": 3599, "token_type": "Bearer" }))
        }))
        .route("/v1/projects/neutrino-test/messages:send", post(move |State(g): State<Google>, headers: HeaderMap, Json(body): Json<Value>| async move {
            let pass = headers["authorization"].to_str().unwrap().to_owned();
            let id = body["message"]["fid"].as_str().unwrap().to_owned();
            let mut seen = g.seen.lock().unwrap();
            let again = seen.iter().any(|(_, b)| b["message"]["fid"] == json!(id));
            seen.push((pass, body));
            match id.as_str() {
                "android-01" => refuse(404, "UNREGISTERED"),
                "android-02" => refuse(403, "SENDER_ID_MISMATCH"),
                "android-03" if !again => refuse(401, "UNAUTHENTICATED"),
                "android-04" if !again => refuse(503, "UNAVAILABLE"),
                "android-05" => refuse(400, "INVALID_ARGUMENT"),
                _ => (StatusCode::OK, Json(json!({ "name": "projects/neutrino-test/messages/1" }))),
            }
        }))
        .with_state(google.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, stand_in).await });
    let key = openssl(&["genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"], "");
    let public = openssl(&["pkey", "-pubout"], &key);
    let account = json!({ "type": "service_account", "project_id": "neutrino-test", "client_email": "push@neutrino-test.example", "private_key": key, "token_uri": format!("{host}/token") });
    assert!(Fcm::new(&host, "{}").is_err());
    let fcm = Fcm::new(&host, &account.to_string()).unwrap();
    let s = Server::ringing(None, None, Way::Real { apple: None, google: Some(fcm) }).await;
    let a = s.join("aoi").await;
    for i in 1..=6 {
        let name = format!("friend{i}");
        let b = s.join(&name).await;
        s.befriend(&a, &b, &name).await;
        let room = s.room(&b, "direct").await;
        register_android(&s, &b, &format!("android-0{i}")).await;
        s.seal(&a.token, &room, "m1", "x").await;
    }
    // Nobody can reach this one, and that harms no other.
    let c = s.join("apple").await;
    s.befriend(&a, &c, "apple").await;
    register(&s, &c, "aaaaaaaa01").await;
    s.seal(&a.token, &s.room(&c, "direct").await, "m1", "x").await;
    tokio::time::sleep(Duration::from_millis(1600)).await;

    let seen = google.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 8, "two were tried again");
    for (_, body) in &seen {
        let message = &body["message"];
        assert_eq!(message["android"], json!({ "priority": "high", "ttl": "604800s" }));
        assert_eq!(message["data"].as_object().unwrap().keys().collect::<Vec<_>>(), ["m"]);
        assert!(message.get("notification").is_none(), "Google would show it as it is");
    }
    let third: Vec<_> = seen.iter().filter(|(_, b)| b["message"]["fid"] == "android-03").map(|(p, _)| p.as_str()).collect();
    assert_eq!(third, ["Bearer pass1", "Bearer pass2"], "a new one after it was refused");
    let signed = google.signed.lock().unwrap().clone();
    assert_eq!(signed.len(), 2, "otherwise the same for all");
    assert_eq!(signed[0]["grant_type"], "urn:ietf:params:oauth:grant-type:jwt-bearer");
    let mut check = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
    check.set_audience(&[format!("{host}/token")]);
    let read = jsonwebtoken::decode::<Value>(signed[0]["assertion"].as_str().unwrap(), &jsonwebtoken::DecodingKey::from_rsa_pem(public.as_bytes()).unwrap(), &check).unwrap();
    assert_eq!((&read.claims["iss"], &read.claims["scope"]), (&json!("push@neutrino-test.example"), &json!("https://www.googleapis.com/auth/firebase.messaging")));

    let left: Vec<String> = chat_server::db::query_scalar("SELECT token FROM pushes ORDER BY token").fetch_all(&s.state.db).await.unwrap();
    assert_eq!(left, ["aaaaaaaa01", "android-03", "android-04", "android-05", "android-06"]);
}
