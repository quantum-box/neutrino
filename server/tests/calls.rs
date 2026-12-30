//! Calls: what the server passes on, to whom, and what it says about the way there.
mod common;

use std::{sync::{Arc, Mutex}, time::Duration};

use axum::{extract::Path, http::HeaderMap, routing::post, Json, Router};
use chat_server::{Calls, Push, Sms, State, Way};
use common::{Person, Server};
use futures_util::StreamExt;
use reqwest::Method;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const CALL: &str = "0123456789abcdef0123456789abcdef";

type Live = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn listen(s: &Server, who: &Person) -> Live {
    let mut request = format!("ws://{}/v1/ws", s.base).into_client_request().unwrap();
    request.headers_mut().insert("authorization", format!("Bearer {}", who.token).parse().unwrap());
    let (mut live, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    // From here on it hears everything.
    live.next().await.unwrap().unwrap();
    live
}

/// The next signal, or none if nothing comes soon.
async fn signal(live: &mut Live) -> Option<Value> {
    tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            let frame = live.next().await?.ok()?;
            let event = frame.into_text().ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or_default();
            if event["type"] == "signal" {
                return Some(event);
            }
        }
    })
    .await
    .ok()
    .flatten()
}

async fn say(s: &Server, who: &Person, room: &str, bytes: &str) -> u16 {
    s.post(&who.token, &format!("/v1/mls/rooms/{room}/signals"), json!({ "call": CALL, "bytes": bytes })).await.0
}

#[tokio::test]
async fn only_the_other_devices_of_the_two_hear_it() {
    let s = Server::start(None).await;
    let (a, b, c) = (s.join("aoi").await, s.join("haru").await, s.join("stranger").await);
    let room = s.befriend(&a, &b, "haru").await;
    s.befriend(&a, &c, "stranger").await;
    let (mut at_a, mut at_b, mut also_b, mut at_c) = (listen(&s, &a).await, listen(&s, &b).await, listen(&s, &b).await, listen(&s, &c).await);

    assert_eq!(say(&s, &a, &room, "c2VhbGVk").await, 200);
    let expected = json!({ "type": "signal", "room_id": room, "call": CALL, "bytes": "c2VhbGVk" });
    assert_eq!(signal(&mut at_b).await, Some(expected.clone()));
    assert_eq!(signal(&mut also_b).await, Some(expected));
    assert_eq!(signal(&mut at_a).await, None, "it knows what it said");
    assert_eq!(signal(&mut at_c).await, None);

    // Nothing is left behind that a device could fetch, or that counts as unread.
    assert!(s.envelopes(&b.token, &room, 0).await.is_empty());

    assert_eq!(say(&s, &c, &room, "c2VhbGVk").await, 404, "not their chat");
    assert_eq!(say(&s, &a, &s.room(&a, "secretary").await, "c2VhbGVk").await, 404);
    let waiting = s.new_device(&b).await;
    assert_eq!(say(&s, &waiting, &room, "c2VhbGVk").await, 403, "a device that nobody has let in");
    assert_eq!(s.call(&a.token, Method::DELETE, &format!("/v1/friends/{}", b.id), Value::Null).await.0, 200);
    assert_eq!(say(&s, &a, &room, "c2VhbGVk").await, 404, "no longer friends");
}

#[tokio::test]
async fn what_makes_no_sense_or_never_ends_is_refused() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    let path = format!("/v1/mls/rooms/{room}/signals");
    for (call, bytes) in [("short", "AAAA".into()), (&CALL.to_uppercase(), "AAAA".into()), (CALL, "???".into()), (CALL, "A".repeat((64 << 10) + 4))] {
        assert_eq!(s.post(&a.token, &path, json!({ "call": call, "bytes": bytes })).await.0, 400);
    }
    chat_server::db::query("INSERT INTO suspensions (user_id) VALUES (?)").bind(&b.id).execute(&s.state.db).await.unwrap();
    assert_eq!(say(&s, &b, &room, "AAAA").await, 403);
    assert_eq!(s.call(&b.token, Method::GET, "/v1/calls/servers", Value::Null).await.0, 403, "a relay costs money");
    let mut last = 200;
    for _ in 0..700 {
        last = say(&s, &a, &room, "AAAA").await;
        if last != 200 {
            break;
        }
    }
    assert_eq!(last, 429);
}

/// Stands in for Cloudflare.
async fn cloudflare(status: u16) -> (String, Arc<Mutex<Vec<(String, String, Value)>>>) {
    let asked: Arc<Mutex<Vec<(String, String, Value)>>> = Arc::default();
    let seen = asked.clone();
    let answer = move |Path(id): Path<String>, headers: HeaderMap, Json(body): Json<Value>| async move {
        seen.lock().unwrap().push((id, headers["authorization"].to_str().unwrap().into(), body));
        let given = json!({ "iceServers": [
            { "urls": ["stun:stun.cloudflare.com:3478"] },
            { "urls": ["turn:turn.cloudflare.com:3478?transport=udp"], "username": "u", "credential": "c" },
        ] });
        (axum::http::StatusCode::from_u16(status).unwrap(), Json(given))
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route("/v1/turn/keys/{id}/credentials/generate-ice-servers", post(answer));
    tokio::spawn(async move { axum::serve(listener, app).await });
    (base, asked)
}

async fn servers(set: impl Fn(&str) -> Option<String>) -> Value {
    let mut s = Server::start(None).await;
    let a = s.join("aoi").await;
    // The same data, with other settings.
    let path = s.dir.path().join("server.db");
    let state = State::open(path.to_str().unwrap(), None, Sms::Off, vec![], Push::new(Way::Off)).await.unwrap().with_calls(Calls::new(set));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    s.base = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move { axum::serve(listener, chat_server::app(state)).await });
    assert_eq!(s.call("", Method::GET, "/v1/calls/servers", Value::Null).await.0, 401);
    s.get(&a.token, "/v1/calls/servers").await["servers"].clone()
}

#[tokio::test]
async fn a_relay_is_there_only_once_it_is_set_up() {
    let stun = json!({ "urls": ["stun:stun.cloudflare.com:3478"] });
    assert_eq!(servers(|_| None).await, json!([stun]));
    assert_eq!(servers(|n| (n == "TURN_KEY_ID").then(|| "abc".into())).await, json!([stun]), "half of it is nothing");
    assert_eq!(servers(|n| (n == "STUN_URLS").then(|| "stun:a:1, stun:b:2".into())).await, json!([{ "urls": ["stun:a:1", "stun:b:2"] }]));
    assert_eq!(servers(|n| (n == "STUN_URLS").then(|| "off".into())).await, json!([]));

    let (host, asked) = cloudflare(201).await;
    let set = move |host: String| move |n: &str| match n {
        "TURN_KEY_ID" => Some("abc123".into()),
        "TURN_KEY_TOKEN" => Some("secret".into()),
        "TURN_HOST" => Some(host.clone()),
        _ => None,
    };
    let relay = json!({ "urls": ["turn:turn.cloudflare.com:3478?transport=udp"], "username": "u", "credential": "c" });
    assert_eq!(servers(set(host)).await, json!([stun, relay]));
    // Cloudflare is not told who asks.
    assert_eq!(*asked.lock().unwrap(), [("abc123".to_string(), "Bearer secret".to_string(), json!({ "ttl": 14400 }))]);

    let (broken, _) = cloudflare(500).await;
    assert_eq!(servers(set(broken)).await, json!([stun]), "the call is tried without it");
    assert_eq!(servers(set("http://127.0.0.1:1".into())).await, json!([stun]));
}
