mod common;

use std::future::IntoFuture;

use chat_server::operators;
use common::*;
use reqwest::{redirect::Policy, Client, Method, StatusCode};
use serde_json::{json, Value};

/// Someone who answers reports, in a browser.
struct Desk {
    base: String,
    http: Client,
    cookie: String,
}

impl Desk {
    async fn open(s: &Server) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(axum::serve(listener, operators::app(s.state.clone())).into_future());
        Self { base, http: Client::builder().redirect(Policy::none()).build().unwrap(), cookie: String::new() }
    }
    async fn enter(&mut self, key: &str) -> StatusCode {
        let reply = self.http.post(format!("{}/login", self.base)).form(&[("key", key)]).send().await.unwrap();
        if let Some(cookie) = reply.headers().get("set-cookie") {
            let cookie = cookie.to_str().unwrap();
            assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"), "{cookie}");
            self.cookie = cookie.split(';').next().unwrap().into();
        }
        reply.status()
    }
    async fn get(&self, path: &str) -> (StatusCode, String) {
        let reply = self.http.get(format!("{}{path}", self.base)).header("cookie", &self.cookie).send().await.unwrap();
        assert!(reply.headers()["content-security-policy"].to_str().unwrap().starts_with("default-src 'none'"));
        assert_eq!(reply.headers()["cache-control"], "no-store");
        (reply.status(), reply.text().await.unwrap())
    }
    async fn send(&self, id: &str, page: &str, what: &str, note: &str) -> StatusCode {
        let form = [("mark", field(page, "mark")), ("seen", field(page, "seen")), ("what", what.into()), ("note", note.into())];
        self.http.post(format!("{}/reports/{id}", self.base)).header("cookie", &self.cookie).form(&form).send().await.unwrap().status()
    }
    /// Opens the report and answers it.
    async fn decide(&self, id: &str, what: &str, note: &str) -> StatusCode {
        let page = self.get(&format!("/reports/{id}")).await.1;
        self.send(id, &page, what, note).await
    }
}

fn field(page: &str, name: &str) -> String {
    let mark = format!("name=\"{name}\" value=\"");
    // The last one is in the form for the answer.
    let at = page.rfind(&mark).unwrap() + mark.len();
    page[at..].split('"').next().unwrap().into()
}

async fn report(s: &Server, by: &Person, about: &Person, messages: Value) -> String {
    assert_eq!(s.post(&by.token, "/v1/reports", json!({ "user_id": about.id, "room_id": "r", "reason": "abuse", "messages": messages })).await.0, 200);
    chat_server::db::query_scalar("SELECT id FROM reports ORDER BY n DESC LIMIT 1").fetch_one(&s.state.db).await.unwrap()
}

#[tokio::test]
async fn only_operators_come_in() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let id = report(&s, &a, &b, json!([])).await;
    let mut desk = Desk::open(&s).await;
    for path in ["/", &format!("/reports/{id}")] {
        assert_eq!(desk.get(path).await.0, 303, "{path}");
        // The apps' address does not have these pages at all.
        assert_eq!(s.call(&a.token, Method::GET, path, Value::Null).await.0, 404);
    }
    assert_eq!(desk.enter("wrong").await, 403);
    assert_eq!(desk.enter(&a.token).await, 403);
    let key = operators::add(&s.state, "佐藤").await.unwrap().unwrap();
    assert!(operators::add(&s.state, "佐藤").await.unwrap().is_none());
    assert_eq!(desk.enter(&key).await, 303);
    assert_eq!(desk.get("/").await.0, 200);

    // A form that another site made up does nothing.
    let page = desk.get(&format!("/reports/{id}")).await.1.replace(&field(&desk.get(&format!("/reports/{id}")).await.1, "mark"), "forged");
    assert_eq!(desk.send(&id, &page, "forever", "x").await, 403);
    assert_eq!(desk.get("/reports/nothing").await.0, 404);

    chat_server::db::query("UPDATE operator_sessions SET expires_at = 0").execute(&s.state.db).await.unwrap();
    assert_eq!(desk.get("/").await.0, 303);
    desk.enter(&key).await;
    assert!(operators::remove(&s.state, "佐藤").await.unwrap());
    assert_eq!(desk.get("/").await.0, 303, "at once");
    assert_eq!(desk.enter(&key).await, 403);
}

#[tokio::test]
async fn a_report_shows_what_was_picked_and_leaves_a_record() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join_as("haru", "<b>はる</b>", "09011112222").await);
    let room = s.befriend(&a, &b, "haru").await;
    s.seal(&b.token, &room, "m1", "SEALED").await;
    let id = report(&s, &a, &b, json!([{ "body": "<script>alert(1)</script>", "created_at": i64::MAX }])).await;
    let mut desk = Desk::open(&s).await;
    desk.enter(&operators::add(&s.state, "佐藤").await.unwrap().unwrap()).await;

    let list = desk.get("/").await.1;
    assert!(list.contains("未対応 1") && list.contains("&lt;b&gt;はる") && !list.contains("24時間を過ぎて"));
    let page = desk.get(&format!("/reports/{id}")).await.1;
    assert!(page.contains("&lt;script&gt;alert(1)&lt;/script&gt;") && !page.contains("<script") && !page.contains("<b>"));
    assert!(page.contains("@haru") && page.contains("@aoi") && page.contains("時刻不明"));
    assert!(!page.contains("SEALED") && !page.contains("U0VBTEVE"));
    chat_server::db::query("UPDATE reports SET created_at = created_at - 90000000").execute(&s.state.db).await.unwrap();
    assert!(desk.get("/").await.1.contains("24時間を過ぎて"));

    assert_eq!(desk.send(&id, &page, "nonsense", "x").await, 400);
    assert_eq!(desk.send(&id, &page, "7", "  ").await, 400, "a suspension needs a reason");
    assert_eq!(desk.send(&id, &page, "lift", "x").await, 400, "not suspended");
    assert_eq!(desk.send(&id, &page, "dismiss", "").await, 303);
    assert_eq!(desk.send(&id, &page, "forever", "二重").await, 409, "someone was faster");
    assert!(desk.get("/").await.1.contains("未対応 0"));
    assert!(desk.get("/?done=true").await.1.contains("停止せず"));

    // The record is about the person, so it also shows with the next report.
    let next = report(&s, &a, &b, json!([])).await;
    let page = desk.get(&format!("/reports/{next}")).await.1;
    assert!(page.contains("別の通報") && page.contains("佐藤") && page.contains("ほかの通報"));
}

#[tokio::test]
async fn the_list_goes_on_after_a_page() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let first = report(&s, &a, &b, json!([])).await;
    for n in 0..50 {
        chat_server::db::query("INSERT INTO reports (id, reporter, reported, room_id, reason, messages, created_at) SELECT ?, reporter, reported, room_id, reason, messages, created_at FROM reports WHERE id = ?").bind(format!("r{n}")).bind(&first).execute(&s.state.db).await.unwrap();
    }
    let mut desk = Desk::open(&s).await;
    desk.enter(&operators::add(&s.state, "佐藤").await.unwrap().unwrap()).await;
    let page = desk.get("/").await.1;
    assert_eq!(page.matches("<li>").count(), 50);
    let next = page.split("href=\"").find(|h| h.contains("from=")).unwrap().split('"').next().unwrap().replace("&amp;", "&");
    let page = desk.get(&next).await.1;
    assert!(page.matches("<li>").count() == 1 && page.contains("/reports/r49") && !page.contains("from="));
}

#[tokio::test]
async fn a_suspended_person_reaches_nobody_until_it_ends() {
    let s = Server::start(None).await;
    let (a, b, c) = (s.join("aoi").await, s.join("haru").await, s.join("mei").await);
    let room = s.befriend(&a, &b, "haru").await;
    s.post(&c.token, "/v1/friends", json!({ "handle": "haru" })).await;
    let link = text(&s.get(&c.token, "/v1/invite").await["url"]);
    let link = format!("/v1/invites/{}/accept", link.rsplit('/').next().unwrap());
    let id = report(&s, &a, &b, json!([])).await;
    let mut desk = Desk::open(&s).await;
    desk.enter(&operators::add(&s.state, "佐藤").await.unwrap().unwrap()).await;
    assert_eq!(desk.decide(&id, "7", "いやがらせ").await, 303);
    assert!(desk.get(&format!("/reports/{id}")).await.1.contains("利用停止中"));

    let group = "a".repeat(32);
    let (status, said) = s.seal(&b.token, &room, "m1", "x").await;
    assert_eq!((status, said["error"].as_str().unwrap().contains("停止")), (403, true));
    for (path, body) in [
        ("/v1/friends".into(), json!({ "handle": "mei" })),
        (format!("/v1/friends/{}/accept", c.id), json!({})),
        (link.clone(), json!({})),
        (format!("/v1/mls/rooms/{group}"), json!({})),
    ] {
        assert_eq!(s.post(&b.token, &path, body).await.0, 403, "{path}");
    }
    // Everything of their own goes on, and so does everybody else.
    let desk_room = s.room(&b, "secretary").await;
    assert_eq!(s.seal(&b.token, &desk_room, "m1", "x").await.0, 200);
    assert_eq!(s.seal(&a.token, &room, "m2", "x").await.0, 200);
    assert_eq!(s.envelopes(&b.token, &room, 0).await.len(), 1);
    let change = json!({ "id": "c1", "bytes": envelope(&room, 0, 3, "x"), "people": [a.id, b.id] });
    assert_eq!(s.post(&b.token, &format!("/v1/mls/rooms/{room}/envelopes"), change).await.0, 200, "their devices may change");
    assert_eq!(s.call(&b.token, Method::DELETE, "/v1/me", Value::Null).await.0, 200);

    let send = |id: &'static str| {
        let body = json!({ "id": id, "bytes": envelope(&room, 1, 1, "x"), "notify": true });
        let (s, b, path) = (&s, &b, format!("/v1/mls/rooms/{room}/envelopes"));
        async move { s.post(&b.token, &path, body).await.0 }
    };
    assert_eq!(send("m3").await, 403);
    chat_server::db::query("UPDATE suspensions SET until = 1").execute(&s.state.db).await.unwrap();
    assert_eq!(send("m3").await, 200, "it ends by itself");
    assert_eq!(desk.decide(&id, "forever", "続いている").await, 303);
    assert_eq!(send("m4").await, 403);
    assert_eq!(desk.decide(&id, "lift", "誤り").await, 303);
    assert_eq!(send("m4").await, 200);
    assert_eq!(s.post(&b.token, &link, json!({})).await.1["status"], "accepted");
    let kinds: Vec<(String, String)> = chat_server::db::query_as("SELECT kind, note FROM report_actions ORDER BY id").fetch_all(&s.state.db).await.unwrap();
    let kinds: Vec<_> = kinds.iter().map(|(k, n)| (&**k, &**n)).collect();
    assert_eq!(kinds, [("suspend", "いやがらせ"), ("suspend", "続いている"), ("lift", "誤り")]);
}

#[tokio::test]
async fn beginning_anew_does_not_end_a_suspension() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let id = report(&s, &a, &b, json!([])).await;
    let mut desk = Desk::open(&s).await;
    desk.enter(&operators::add(&s.state, "佐藤").await.unwrap().unwrap()).await;
    desk.decide(&id, "forever", "詐欺").await;

    let new = s.new_device(&b).await;
    let own = keys_ask(json!({ "op": "person", "account": uuid::Uuid::new_v4().to_string(), "device": new.secret }));
    let ask = json!({ "list": own["mine"]["list"], "sealed": own["recovery"]["sealed"], "box": own["recovery"]["box"] });
    assert_eq!(s.post(&new.token, "/v1/restart", ask).await.0, 200);
    chat_server::db::query("UPDATE restarts SET ready_at = 0").execute(&s.state.db).await.unwrap();
    assert_eq!(s.post(&new.token, "/v1/restart/finish", json!({})).await.0, 200);
    let add = || s.post(&new.token, "/v1/friends", json!({ "handle": "aoi" }));
    assert_eq!(add().await.0, 403);

    // The old report leads to the account they use now.
    let page = desk.get(&format!("/reports/{id}")).await.1;
    assert!(page.contains("利用停止中") && page.contains("@haru") && page.contains("詐欺"));
    assert_eq!(desk.decide(&id, "lift", "本人に確認").await, 303);
    assert_eq!(add().await.0, 200);
}

#[tokio::test]
async fn a_suspended_person_takes_nobody_out_of_a_group() {
    let s = Server::start(None).await;
    let (a, b, c) = (s.join("aoi").await, s.join("haru").await, s.join("mei").await);
    s.befriend(&b, &a, "aoi").await;
    s.befriend(&b, &c, "mei").await;
    let group = "a".repeat(32);
    let path = format!("/v1/mls/rooms/{group}/envelopes");
    assert_eq!(s.post(&b.token, &format!("/v1/mls/rooms/{group}"), json!({})).await.0, 200);
    let change = |epoch: u64, id: String, people: Vec<String>| {
        let (s, b, path) = (&s, &b, &path);
        let body = json!({ "id": id, "bytes": envelope(&group, epoch, 3, "x"), "people": people });
        async move { s.post(&b.token, path, body).await.0 }
    };
    let (all, without_a, alone) = (vec![a.id.clone(), b.id.clone(), c.id.clone()], vec![b.id.clone(), c.id.clone()], vec![b.id.clone()]);
    assert_eq!(change(0, "c1".into(), all.clone()).await, 200);
    chat_server::db::query("INSERT INTO suspensions (user_id, until) VALUES (?, NULL)").bind(&b.id).execute(&s.state.db).await.unwrap();
    assert_eq!(change(1, "c2".into(), without_a.clone()).await, 403);
    assert_eq!(change(1, "c3".into(), all).await, 200, "their own devices");

    // Whoever said goodbye is taken out by whichever device hears of it first.
    let bye = json!({ "id": "leave-1", "bytes": envelope(&group, 2, 1, "x") });
    assert_eq!(s.post(&a.token, &path, bye).await.0, 200);
    assert_eq!(change(2, "c4".into(), alone.clone()).await, 403, "the other one has not left");
    assert_eq!(change(2, "c5".into(), without_a).await, 200);
    chat_server::db::query("UPDATE users SET closed_at = 1 WHERE id = ?").bind(&c.id).execute(&s.state.db).await.unwrap();
    assert_eq!(change(3, "c6".into(), alone).await, 200);
}
