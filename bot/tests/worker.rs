//! What Cloudflare does in its own way: going back on what was begun, live connections, and the
//! clock that closes accounts. Both servers pass this. How to choose: ../e2ee/tests/harness/mod.rs
#[allow(unused)]
#[path = "../../e2ee/tests/harness/mod.rs"]
mod harness;

use e2ee::remote::Wire;
use harness::*;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tungstenite::{Message, client::IntoClientRequest};

#[test]
fn a_mistake_leaves_nothing_behind() {
    let w = Server::start();
    w.sign_up("aoi", "09000000001");
    let ticket = w.ticket("09000000002");
    let device = ask(json!({ "op": "device" }));
    let made = ask(json!({ "op": "person", "account": ticket["account"], "device": device["secret"] }));
    let signed = ask(json!({ "op": "sign_in", "device": device["secret"], "ticket": ticket["ticket"] }));
    let sign_up = |handle: &str| w.http("").call("POST", "/v1/signup", Some(json!({
        "handle": handle, "name": handle, "list": made["mine"]["list"], "sealed": made["recovery"]["sealed"], "box": made["recovery"]["box"],
        "ticket": ticket["ticket"], "device": signed["public"], "signature": signed["signature"], "device_name": "iPhone" })));
    // The ticket was already used up when it turns out that the ID is taken.
    assert_eq!(sign_up("aoi").0, 409);
    assert_eq!(sign_up("haru").0, 200);
    assert_eq!(sign_up("mei").0, 410);
}

#[test]
fn news_arrives_at_once_and_the_line_shows_that_it_is_alive() {
    let w = Server::start();
    let (a, b) = (w.sign_up("aoi", "09000000001"), w.sign_up("haru", "09000000002"));
    let mut request = format!("{}/v1/ws", w.base.replacen("http", "ws", 1)).into_client_request().unwrap();
    request.headers_mut().insert("authorization", format!("Bearer {}", b.http.token).parse().unwrap());
    let stream = std::net::TcpStream::connect(w.base.trim_start_matches("http://")).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(40))).unwrap();
    let mut line = tungstenite::client(request, stream).unwrap().0;
    // Up to the first of this kind, and what it was.
    let mut wait = |kind: &str| loop {
        let said = match line.read().unwrap() {
            Message::Text(text) => serde_json::from_str::<Value>(&text).unwrap()["type"].clone(),
            // Cloudflare does not let a Worker send these, so it says the same in words.
            Message::Ping(_) => "still_here".into(),
            other => panic!("{other:?}"),
        };
        if said == kind { return Instant::now() }
    };
    let open = wait("refresh");
    let asked = Instant::now();
    w.ok(&a.http.token, "POST", "/v1/friends", json!({ "handle": "haru" }));
    assert!(wait("refresh") - asked < Duration::from_secs(2));
    // The apps hang up after a minute of silence.
    assert!(wait("still_here") - open < Duration::from_secs(35));
}

#[test]
fn an_account_is_closed_when_its_time_has_come_though_nobody_asks() {
    let w = Server::start();
    let a = w.sign_up("aoi", "09000000001");
    w.ok(&a.http.token, "DELETE", "/v1/me", Value::Null);
    let open = |w: &Server| {
        let db = rusqlite::Connection::open(w.dir.path().join("server.db")).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        db
    };
    assert_eq!(open(&w).execute("UPDATE users SET leaves_at = 1 WHERE leaves_at > 0", []).unwrap(), 1);
    // A server that begins looks at once, and then every ten minutes. Nothing is asked of it here.
    let w = w.fork();
    let closed = || open(&w).query_row("SELECT closed_at > 0 FROM users WHERE id = ?", [&a.id], |r| r.get::<_, bool>(0)).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while !closed() {
        assert!(Instant::now() < end, "still there");
        std::thread::sleep(Duration::from_millis(100));
    }
}
