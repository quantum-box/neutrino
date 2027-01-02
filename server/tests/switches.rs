//! What the company can stop with Tachyon's feature flags, and that everything else goes on. Tachyon is played here.
mod common;
use std::sync::{Arc, Mutex};

use axum::{body::Bytes, http::{HeaderMap, StatusCode, Uri}, Json, Router};
use chat_server::{Calls, Painter, Part, Secretary, Switches};
use common::{register, Server};
use reqwest::Method;
use serde_json::{json, Value};

#[derive(Clone, Default)]
struct Tachyon {
    on: Arc<Mutex<Vec<&'static str>>>,
    broken: Arc<Mutex<bool>>,
    /// How often somebody asked for the flags.
    asked: Arc<Mutex<usize>>,
}

impl Tachyon {
    async fn server(&self) -> Server {
        let me = self.clone();
        let answer = move |at: Uri, headers: HeaderMap, body: Bytes| async move {
            if at.path().starts_with("/v1/turn/") {
                return (StatusCode::CREATED, Json(json!({ "iceServers": [{ "urls": ["turn:relay"], "username": "u", "credential": "c" }] })));
            }
            if at.path() != "/v1/feature-flags/values" {
                return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({})));
            }
            assert_eq!((&headers["authorization"], &headers["x-operator-id"]), (&"Bearer secret".parse().unwrap(), &"tn_test".parse().unwrap()));
            *me.asked.lock().unwrap() += 1;
            if *me.broken.lock().unwrap() {
                return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({})));
            }
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body.as_object().unwrap().len(), 1, "the names of the flags, and nothing else");
            let on = me.on.lock().unwrap();
            let values: Vec<_> = body["keys"].as_array().unwrap().iter().map(|key| json!({ "key": key, "enabled": on.iter().any(|k| key == k), "resolved": true })).collect();
            (StatusCode::OK, Json(json!({ "values": values })))
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, Router::new().fallback(answer)).await });
        let set = |name: &str| match name {
            "TACHYON_API_KEY" | "TACHYON_CHAT_KEY" | "TURN_KEY_TOKEN" => Some("secret".into()),
            "TACHYON_TENANT_ID" => Some("tn_test".into()),
            "TURN_KEY_ID" => Some("abc".into()),
            "TACHYON_HOST" | "TURN_HOST" => Some(host.clone()),
            _ => None,
        };
        Server::dressed(Secretary::new(set), |state| state.with_switches(Switches::new(set)).with_calls(Calls::new(set)).with_painter(Painter::new(set))).await
    }
}

/// What each part says to somebody who wants it, as the numbers of its answers.
async fn all(s: &Server, who: &common::Person, room: &str, n: usize) -> Vec<u16> {
    let file = s.http.put(format!("http://{}/v1/mls/rooms/{room}/files/{n:032x}", s.base)).bearer_auth(&who.token).body(vec![7u8; 10]).send().await.unwrap().status().as_u16();
    let ticket = s.ticket(&format!("+8190{n:08}")).await;
    let (signup, _, _) = s.sign_up(&format!("new_{n}"), "新しい人", &format!("+8190{n:08}"), &ticket).await;
    let bot = keys::Bot::generate().unwrap().0;
    vec![
        signup,
        s.post(&who.token, "/v1/bots", register(who, &bot, "天気")).await.0,
        file,
        s.post(&who.token, "/v1/stickers/sets", json!({ "id": format!("{n:032x}"), "key": "0".repeat(64), "wishes": ["眠る"] })).await.0,
        s.post(&who.token, "/v1/assist", json!({ "what": "desk", "name": "あおい", "said": [{ "me": true, "text": "牛乳" }], "tasks": [] })).await.0,
    ]
}

#[tokio::test]
async fn each_flag_stops_its_part_and_chats_go_on() {
    let tachyon = Tachyon::default();
    let s = tachyon.server().await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    // The secretary has nobody behind it here.
    assert_eq!(all(&s, &a, &room, 1).await, [200, 200, 200, 200, 502]);
    assert_eq!(*tachyon.asked.lock().unwrap(), 1, "once for everybody, for a while");
    assert_eq!(s.get(&a.token, "/v1/calls/servers").await["servers"].as_array().unwrap().len(), 2);

    *tachyon.on.lock().unwrap() = Part::ALL.map(Part::flag).to_vec();
    s.state.switches.grow_old();
    assert_eq!(all(&s, &a, &room, 2).await, [503; 5]);
    assert_eq!(s.get(&a.token, "/v1/calls/servers").await["servers"].as_array().unwrap().len(), 1, "calls are tried without the relay");
    assert_eq!(s.call(&a.token, Method::GET, "/v1/home", Value::Null).await.0, 200);
    assert_eq!(s.call(&a.token, Method::GET, &format!("/v1/mls/rooms/{room}/envelopes?after=0"), Value::Null).await.0, 200);
    let (_, said) = s.post(&a.token, "/v1/stickers/sets", json!({ "id": "f".repeat(32), "key": "0".repeat(64), "wishes": ["眠る"] })).await;
    assert!(said.to_string().contains("一時的に止めています"), "{said}");
    // What was asked for before can still be fetched.
    assert_eq!(s.call(&a.token, Method::GET, &format!("/v1/stickers/sets/{:032x}", 1), Value::Null).await.0, 200);

    *tachyon.on.lock().unwrap() = vec![Part::Bots.flag()];
    s.state.switches.grow_old();
    assert_eq!(all(&s, &a, &room, 3).await, [200, 503, 200, 200, 502]);
}

#[tokio::test]
async fn when_tachyon_does_not_answer_nothing_changes() {
    let tachyon = Tachyon::default();
    let s = tachyon.server().await;
    *tachyon.broken.lock().unwrap() = true;
    assert!(!s.state.switches.is_stopped(Part::Signup).await);
    *tachyon.broken.lock().unwrap() = false;
    *tachyon.on.lock().unwrap() = vec![Part::Signup.flag()];
    assert!(!s.state.switches.is_stopped(Part::Signup).await, "not asked again at once");
    s.state.switches.grow_old();
    assert!(s.state.switches.is_stopped(Part::Signup).await);
    *tachyon.broken.lock().unwrap() = true;
    s.state.switches.grow_old();
    assert!(s.state.switches.is_stopped(Part::Signup).await, "what was stopped stays stopped");
    assert!(!s.state.switches.is_stopped(Part::Photos).await);
}
