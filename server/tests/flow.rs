mod common;

use std::time::Duration;

use common::{text, Server};
use futures_util::StreamExt;
use reqwest::Method;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

#[tokio::test]
async fn friends_chat_live_and_strangers_cannot() {
    let s = Server::start(None).await;
    let (a, b, c) = (s.join("aoi").await, s.join("haru").await, s.join("stranger").await);
    let room = s.befriend(&a, &b, "haru").await;

    let mut request = format!("ws://{}/v1/ws", s.base).into_client_request().unwrap();
    request.headers_mut().insert("authorization", format!("Bearer {}", b.token).parse().unwrap());
    let (mut live, _) = tokio_tungstenite::connect_async(request).await.unwrap();

    let (status, first) = s.seal(&a.token, &room, "m1", "x").await;
    assert_eq!((status, &first["result"]), (200, &json!("accepted")));
    let event = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(frame) = live.next().await.unwrap().unwrap().into_text() {
                if let Ok(event) = serde_json::from_str::<Value>(&frame) {
                    if event["type"] == "envelope" {
                        return event;
                    }
                }
            }
        }
    })
    .await
    .unwrap();
    assert_eq!((&event["room_id"], &event["n"]), (&json!(room), &first["n"]));

    // A retry of the same send must not post twice.
    assert_eq!(s.seal(&a.token, &room, "m1", "x").await.1, first);
    assert_eq!(s.envelopes(&b.token, &room, 0).await.len(), 1);

    // Unread, then read. A read position past the end is clamped.
    let unread = |home: Value| home["rooms"].as_array().unwrap().iter().find(|r| r["kind"] == "direct").unwrap()["unread"].clone();
    assert_eq!(unread(s.get(&b.token, "/v1/home").await), 1);
    assert_eq!(unread(s.get(&a.token, "/v1/home").await), 0);
    s.post(&b.token, &format!("/v1/rooms/{room}/read"), json!({ "seq": i64::MAX / 2 })).await;
    assert_eq!(unread(s.get(&b.token, "/v1/home").await), 0);
    s.seal(&a.token, &room, "m2", "y").await;
    assert_eq!(unread(s.get(&b.token, "/v1/home").await), 1);

    // Someone outside the room can neither read nor write.
    assert_eq!(s.seal(&c.token, &room, "x", "z").await.1["result"], "refused");
    assert_eq!(s.call(&c.token, Method::GET, &format!("/v1/mls/rooms/{room}/envelopes?after=0"), Value::Null).await.0, 404);

    // Removing a friend stops direct messages both ways.
    s.call(&b.token, Method::DELETE, &format!("/v1/friends/{}", a.id), Value::Null).await;
    assert_eq!(s.seal(&a.token, &room, "m3", "z").await.0, 403);
    assert_eq!(s.seal(&b.token, &room, "m4", "z").await.0, 403);
}

#[tokio::test]
async fn what_people_say_is_not_taken_in_the_open() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    assert_eq!(s.post(&a.token, &format!("/v1/rooms/{room}/messages"), json!({ "client_id": "1", "body": "目印の文" })).await.0, 404);
    let messages = format!("/v1/rooms/{room}/messages");
    assert_eq!(s.call(&a.token, Method::GET, &messages, Value::Null).await.0, 404);
    for (path, body) in [
        (format!("/v1/rooms/{room}/cards"), json!({ "kind": "poll", "client_id": "p", "title": "目印", "options": ["1", "2"] })),
        (format!("/v1/rooms/{room}/assist"), json!({ "kind": "summary" })),
        ("/v1/groups".into(), json!({ "title": "目印", "member_ids": [b.id] })),
    ] {
        assert_eq!(s.post(&a.token, &path, body).await.0, 404, "{path}");
    }
    let kept: i64 = chat_server::db::query_scalar("SELECT (SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name = 'messages') + (SELECT COUNT(*) FROM envelopes) + (SELECT COUNT(*) FROM rooms WHERE title <> '')")
        .fetch_one(&s.state.db)
        .await
        .unwrap();
    assert_eq!(kept, 0);
}

#[tokio::test]
async fn a_report_holds_only_what_was_picked() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let report = |who: &str, reason: &str, messages: Value| json!({ "user_id": who, "room_id": "r", "reason": reason, "messages": messages });
    let one = json!([{ "body": "選んだ文", "created_at": 5 }]);
    assert_eq!(s.post(&a.token, "/v1/reports", report(&b.id, "spam", one.clone())).await.0, 200);
    let kept: (String, String, String) = chat_server::db::query_as("SELECT reporter, reported, messages FROM reports").fetch_one(&s.state.db).await.unwrap();
    assert_eq!((kept.0, kept.1), (a.id.clone(), b.id.clone()));
    assert_eq!(serde_json::from_str::<Value>(&kept.2).unwrap(), one);

    let many = Value::from(vec![one[0].clone(); 21]);
    assert_eq!(s.post(&a.token, "/v1/reports", report(&b.id, "spam", many)).await.0, 400);
    assert_eq!(s.post(&a.token, "/v1/reports", report(&b.id, "bored", json!([]))).await.0, 400);
    assert_eq!(s.post(&a.token, "/v1/reports", report(&a.id, "spam", json!([]))).await.0, 404);
    assert_eq!(s.post(&a.token, "/v1/reports", report("nobody", "spam", json!([]))).await.0, 404);
    for _ in 0..29 {
        assert_eq!(s.post(&a.token, "/v1/reports", report(&b.id, "other", json!([]))).await.0, 200);
    }
    assert_eq!(s.post(&a.token, "/v1/reports", report(&b.id, "other", json!([]))).await.0, 429);
}

#[tokio::test]
async fn an_invite_link_makes_friends_until_it_is_stopped() {
    let s = Server::start(None).await;
    let (a, b, c) = (s.join("aoi").await, s.join("haru").await, s.join("mei").await);
    let code = |invite: &Value| text(&invite["url"]).rsplit('/').next().unwrap().to_owned();
    let link = s.get(&a.token, "/v1/invite").await;
    let first = code(&link);
    assert_eq!(first, code(&s.get(&a.token, "/v1/invite").await), "the same link while it lasts");
    let end = japan(link["expires_at"].as_i64().unwrap());
    assert_eq!(end.format("%H:%M").to_string(), "23:59");
    assert_eq!((end.date_naive() - japan(chat_server::now_ms()).date_naive()).num_days(), 7);

    // Looking changes nothing; accepting makes both friends at once, however often it is repeated.
    let seen = s.get(&b.token, &format!("/v1/invites/{first}")).await;
    assert_eq!((seen["user"]["id"].as_str().unwrap(), seen["status"].as_str().unwrap()), (a.id.as_str(), "none"));
    assert_eq!(s.get(&a.token, &format!("/v1/invites/{first}")).await["status"], "self");
    assert_eq!(s.post(&a.token, &format!("/v1/invites/{first}/accept"), json!({})).await.0, 400);
    for _ in 0..2 {
        assert_eq!(s.post(&b.token, &format!("/v1/invites/{first}/accept"), json!({})).await.1["status"], "accepted");
    }
    let room = s.room(&a, "direct").await;
    assert_eq!(room, s.room(&b, "direct").await);
    // The inviter is told once, and the one who joined is not.
    assert_eq!(s.get(&a.token, "/v1/home").await["joined"][0]["id"].as_str(), Some(b.id.as_str()));
    assert_eq!(s.get(&b.token, "/v1/home").await["joined"], json!([]));
    s.call(&a.token, Method::DELETE, &format!("/v1/joined/{}", b.id), Value::Null).await;
    s.post(&b.token, &format!("/v1/invites/{first}/accept"), json!({})).await;
    assert_eq!(s.get(&a.token, "/v1/home").await["joined"], json!([]));
    assert_eq!(s.seal(&a.token, &room, "m1", "x").await.0, 200);
    assert_eq!(s.get(&b.token, &format!("/v1/invites/{first}")).await["status"], "friends");

    // Someone turned away cannot come back with the old link alone.
    s.call(&a.token, Method::DELETE, &format!("/v1/friends/{}", b.id), Value::Null).await;
    assert_eq!(s.post(&b.token, &format!("/v1/invites/{first}/accept"), json!({})).await.1["status"], "pending");
    assert_eq!(s.seal(&b.token, &room, "m2", "x").await.0, 403);
    assert_eq!(s.get(&a.token, "/v1/users/haru").await["status"], "asking");
    assert_eq!(s.get(&b.token, "/v1/users/aoi").await["status"], "asked");
    s.post(&a.token, &format!("/v1/friends/{}/accept", b.id), json!({})).await;
    assert_eq!(s.seal(&b.token, &room, "m2", "x").await.0, 200);

    // A new link stops the old one.
    let renewed = s.call(&a.token, Method::DELETE, "/v1/invite", Value::Null).await.1;
    assert_ne!(first, code(&renewed));
    assert_eq!(s.post(&c.token, &format!("/v1/invites/{first}/accept"), json!({})).await.0, 404);
    assert_eq!(s.http.get(format!("http://{}/i/{first}", s.base)).send().await.unwrap().status(), 404);

    // So does time, and a link about to expire is not handed out again.
    let second = code(&renewed);
    let expire = |at: i64| chat_server::db::query("UPDATE invites SET expires_at = ?").bind(at).execute(&s.state.db);
    expire(chat_server::now_ms() + 24 * 3600 * 1000).await.unwrap();
    assert_ne!(second, code(&s.get(&a.token, "/v1/invite").await));
    assert_eq!(s.call(&c.token, Method::GET, &format!("/v1/invites/{second}"), Value::Null).await.0, 200);
    expire(chat_server::now_ms() - 1).await.unwrap();
    assert_eq!(s.post(&c.token, &format!("/v1/invites/{second}/accept"), json!({})).await.0, 404);
}

#[tokio::test]
async fn the_invite_page_escapes_names_and_searches_are_limited() {
    let s = Server::start(None).await;
    let eve = s.join_as("eve", "<b>\"x\"</b>", "09011112222").await.token;
    let url = text(&s.get(&eve, "/v1/invite").await["url"]);
    let code = url.rsplit('/').next().unwrap();
    let page = s.http.get(format!("http://{}/i/{code}", s.base)).send().await.unwrap();
    assert_eq!(page.headers()["cache-control"], "no-store");
    let html = page.text().await.unwrap();
    assert!(html.contains("&lt;b&gt;") && !html.contains("<b>"));
    assert!(html.contains(&format!("musubi://i/{code}")));

    // The codes of devices and bots are in the part of the link that is never sent here. Nothing on these pages may read it.
    for path in ["d", "b"] {
        let page = s.http.get(format!("http://{}/{path}", s.base)).send().await.unwrap();
        assert_eq!(page.status(), 200);
        assert_eq!(page.headers()["referrer-policy"], "no-referrer");
        assert!(page.headers()["content-security-policy"].to_str().unwrap().starts_with("default-src 'none'"));
        assert!(!page.text().await.unwrap().contains("<script"));
    }
    // No app is named unless the settings name one.
    for name in ["apple-app-site-association", "assetlinks.json"] {
        assert_eq!(s.http.get(format!("http://{}/.well-known/{name}", s.base)).send().await.unwrap().status(), 404);
    }

    let mut last = 0;
    for _ in 0..31 {
        last = s.call(&eve, Method::GET, "/v1/users/nobody", Value::Null).await.0;
    }
    // The minute may turn over once while this runs.
    if last != 429 {
        for _ in 0..31 {
            last = s.call(&eve, Method::GET, "/v1/users/nobody", Value::Null).await.0;
        }
    }
    assert_eq!(last, 429);
}

fn japan(ms: i64) -> chrono::DateTime<chrono::FixedOffset> {
    chrono::DateTime::from_timestamp_millis(ms).unwrap().with_timezone(&chrono::FixedOffset::east_opt(9 * 3600).unwrap())
}
