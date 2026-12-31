mod common;

use common::{Person, Server};
use reqwest::Method;
use serde_json::{json, Value};

const NAME: &str = "0123456789abcdef0123456789abcdef";

async fn put(s: &Server, who: &Person, room: &str, file: &str, bytes: Vec<u8>) -> u16 {
    s.http.put(format!("http://{}/v1/mls/rooms/{room}/files/{file}", s.base)).bearer_auth(&who.token).body(bytes).send().await.unwrap().status().as_u16()
}

async fn get(s: &Server, who: &str, room: &str, file: &str) -> (u16, Vec<u8>) {
    let reply = s.http.get(format!("http://{}/v1/mls/rooms/{room}/files/{file}", s.base)).bearer_auth(who).send().await.unwrap();
    (reply.status().as_u16(), reply.bytes().await.unwrap().to_vec())
}

#[tokio::test]
async fn only_those_in_the_room_get_a_photo() {
    let s = Server::start(None).await;
    let (a, b, c) = (s.join("aoi").await, s.join("haru").await, s.join("stranger").await);
    let room = s.befriend(&a, &b, "haru").await;
    let sealed = vec![7; 3 << 20];
    assert_eq!(put(&s, &a, &room, NAME, sealed.clone()).await, 200, "more than other requests may hold");
    assert_eq!(get(&s, &b.token, &room, NAME).await, (200, sealed.clone()));
    assert_eq!(put(&s, &a, &room, NAME, sealed.clone()).await, 200, "trying again does no harm");

    // Nobody changes what was sent, not even whoever sent it.
    assert_eq!(put(&s, &a, &room, NAME, vec![8; 3]).await, 409);
    assert_eq!(put(&s, &a, &room, NAME, vec![8; 3 << 20]).await, 200);
    assert_eq!(put(&s, &b, &room, NAME, sealed.clone()).await, 409);
    assert_eq!(get(&s, &b.token, &room, NAME).await.1, sealed);

    let others = s.befriend(&a, &c, "stranger").await;
    let theirs = s.room(&c, "direct").await;
    assert_eq!(get(&s, &c.token, &room, NAME).await.0, 404);
    assert_eq!(get(&s, &c.token, &theirs, NAME).await.0, 404, "not by way of another room either");
    assert_eq!(get(&s, "", &room, NAME).await.0, 401);
    assert_eq!(put(&s, &c, &room, &"a".repeat(32), vec![1]).await, 404);
    let waiting = s.new_device(&b).await;
    assert_eq!(get(&s, &waiting.token, &room, NAME).await.0, 403, "a device that nobody has let in");
    assert!(others != NAME);
}

#[tokio::test]
async fn what_is_no_photo_or_too_much_is_refused() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    for name in ["short", "0123456789ABCDEF0123456789ABCDEF", "..%2F..%2F..%2F..%2F..%2Fetc%2Fpasswd12345"] {
        assert_eq!(put(&s, &a, &room, name, vec![1]).await, 400, "{name}");
    }
    assert_eq!(put(&s, &a, &room, NAME, vec![]).await, 400);
    assert_eq!(put(&s, &a, &room, NAME, vec![1; (4 << 20) + 1]).await, 413);
    let desk = s.room(&a, "secretary").await;
    assert_eq!(put(&s, &a, &desk, NAME, vec![1]).await, 403);
    // Everything else still has the smaller limit.
    assert_eq!(s.post(&a.token, "/v1/reports", json!({ "reason": "x".repeat(2 << 20) })).await.0, 413);

    chat_server::db::query("INSERT INTO files (id, room_id, user_id, size, at) VALUES ('x', ?, ?, ?, ?)").bind(&room).bind(&a.id).bind(1i64 << 30).bind(chat_server::now_ms()).execute(&s.state.db).await.unwrap();
    assert_eq!(put(&s, &a, &room, NAME, vec![1]).await, 429);
    chat_server::db::query("INSERT INTO suspensions (user_id) VALUES (?)").bind(&b.id).execute(&s.state.db).await.unwrap();
    assert_eq!(put(&s, &b, &room, NAME, vec![1]).await, 403);
}

#[tokio::test]
async fn whoever_was_taken_out_keeps_what_they_saw() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    s.befriend(&a, &b, "haru").await;
    let room = "fedcba9876543210fedcba9876543210";
    assert_eq!(s.post(&a.token, &format!("/v1/mls/rooms/{room}"), json!({})).await.0, 200);
    let change = |epoch, id: &str, people: Vec<&str>| json!({ "id": id, "bytes": common::envelope(room, epoch, 3, "x"), "people": people });
    let path = format!("/v1/mls/rooms/{room}/envelopes");
    assert_eq!(s.post(&a.token, &path, change(0, "c1", vec![&a.id, &b.id])).await.1["result"], "accepted");
    assert_eq!(put(&s, &a, room, NAME, vec![1, 2]).await, 200);
    assert_eq!(s.post(&a.token, &path, change(1, "c2", vec![&a.id])).await.1["result"], "accepted");
    assert_eq!(get(&s, &b.token, room, NAME).await, (200, vec![1, 2]));
    assert_eq!(put(&s, &b, room, &"b".repeat(32), vec![1]).await, 404);
    assert_eq!(s.call(&b.token, Method::GET, "/v1/home", Value::Null).await.0, 200);
}

#[tokio::test]
async fn only_whoever_sent_a_photo_can_take_it_back() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    assert_eq!(put(&s, &a, &room, NAME, vec![1, 2]).await, 200);
    let remove = async |who: &Person, room: &str, file: &str| s.call(&who.token, Method::DELETE, &format!("/v1/mls/rooms/{room}/files/{file}"), Value::Null).await.0;
    // The answer tells nobody whether there is one.
    assert_eq!(remove(&b, &room, NAME).await, 200);
    assert_eq!(remove(&a, "another", NAME).await, 200);
    assert_eq!(get(&s, &b.token, &room, NAME).await, (200, vec![1, 2]));
    assert_eq!(remove(&a, &room, "..%2Fx").await, 404);
    for _ in 0..2 {
        assert_eq!(remove(&a, &room, NAME).await, 200);
        assert_eq!(get(&s, &b.token, &room, NAME).await.0, 404);
    }
    let left: i64 = chat_server::db::query_scalar("SELECT COUNT(*) FROM files").fetch_one(&s.state.db).await.unwrap();
    assert_eq!(left, 0);
}
