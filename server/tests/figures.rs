//! The numbers of each day, and how they get to TACHYON Field. Field is played by a server of our own.
mod common;

use std::{collections::BTreeMap, future::IntoFuture, sync::{Arc, Mutex}};

use axum::{extract::State as Ctx, http::{HeaderMap, StatusCode}, routing::{post, put}, Json, Router};
use chat_server::{db, figures_at, Field, Files, Push, Sms, State, Way};
use serde_json::Value;

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
/// Midnight in Japan, at the beginning of 2027-01-05.
const FIFTH: i64 = 1_799_074_800_000;

#[derive(Default)]
struct Inner {
    /// What is in Field now, by day and item.
    kept: Mutex<BTreeMap<(String, String), i64>>,
    /// How many figures each request had.
    sizes: Mutex<Vec<usize>>,
    broken: Mutex<bool>,
}
type Pretended = Arc<Inner>;

async fn take(Ctx(f): Ctx<Pretended>, headers: HeaderMap, Json(body): Json<Value>) -> StatusCode {
    assert_eq!((&headers["authorization"], &headers["x-operator-id"]), (&"Bearer only-sends".parse().unwrap(), &"tn_1".parse().unwrap()));
    assert_eq!(body["app"], serde_json::json!({ "key": "neutrino", "name": "neutrino" }));
    if *f.broken.lock().unwrap() {
        return StatusCode::SERVICE_UNAVAILABLE;
    }
    let figures = body["figures"].as_array().unwrap();
    f.sizes.lock().unwrap().push(figures.len());
    for figure in figures {
        assert_eq!(figure.as_object().unwrap().len(), 3, "a day, an item and a number, and nothing else");
        let text = |key: &str| figure[key].as_str().unwrap().to_owned();
        f.kept.lock().unwrap().insert((text("day"), text("item")), figure["value"].as_i64().unwrap());
    }
    StatusCode::NO_CONTENT
}

/// Tachyon, which gives the pass.
async fn exchange(Json(body): Json<Value>) -> Json<Value> {
    assert_eq!(body, serde_json::json!({
        "appId": "app_1", "operatorId": "tn_1", "environment": "production", "action": "field:RecordAppFigures", "subjectToken": "nobody", "ttlSeconds": 300,
    }));
    Json(serde_json::json!({ "tokenType": "Bearer", "accessToken": "only-sends" }))
}

struct Desk {
    state: State,
    field: Pretended,
    _dir: tempfile::TempDir,
}

impl Desk {
    async fn open(with_field: bool) -> Self {
        let field = Pretended::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(axum::serve(listener, Router::new().route("/v1/erp/app-figures", put(take)).route("/v1/auth/workload-identities/token/exchange", post(exchange)).with_state(field.clone())).into_future());
        let dir = tempfile::tempdir().unwrap();
        let state = State::open(dir.path().join("server.db").to_str().unwrap(), None, Sms::Off, vec![], Push::new(Way::Off)).await.unwrap().with_files(Files::Off);
        let state = if with_field { state.with_field(Field::new(&url, "tn_1".into(), "app_1".into(), &url)) } else { state };
        Self { state, field, _dir: dir }
    }

    async fn sql(&self, statement: &str) {
        db::query(statement).execute(&self.state.db).await.unwrap();
    }

    async fn person(&self, id: &str, kind: &str, at: i64) {
        self.sql(&format!("INSERT INTO users (id, handle, name, kind, created_at) VALUES ('{id}', '{id}', '{id}', '{kind}', {at})")).await;
        self.sql(&format!("INSERT INTO devices (key, user_id, name, login_kind, login_subject, active, added_at, seen_at) VALUES ('d-{id}', '{id}', '', 'apple', '{id}', 1, {at}, {at})")).await;
    }

    async fn seen(&self, id: &str, at: i64) {
        self.sql(&format!("UPDATE devices SET seen_at = {at} WHERE user_id = '{id}'")).await;
    }

    async fn look(&self, now: i64) {
        figures_at(&self.state, now).await.unwrap();
    }

    fn at(&self, day: &str, item: &str) -> Option<i64> {
        self.field.kept.lock().unwrap().get(&(day.to_owned(), item.to_owned())).copied()
    }
}

#[tokio::test]
async fn people_are_counted_once_and_bots_never() {
    let d = Desk::open(true).await;
    d.person("a", "human", FIFTH + HOUR).await;
    d.person("b", "human", FIFTH - 1).await;
    d.person("bot", "bot", FIFTH + HOUR).await;
    // c began anew today, and e left for good.
    d.person("c", "human", FIFTH - 9 * DAY).await;
    d.person("c2", "human", FIFTH + 2 * HOUR).await;
    d.sql(&format!("UPDATE users SET closed_at = {}, successor = 'c2' WHERE id = 'c'", FIFTH + 2 * HOUR)).await;
    d.person("e", "human", FIFTH - 9 * DAY).await;
    d.sql(&format!("UPDATE users SET closed_at = {} WHERE id = 'e'", FIFTH + HOUR)).await;
    d.sql("DELETE FROM devices WHERE user_id IN ('c', 'e')").await;
    d.sql("INSERT INTO friends (user_id, friend_id, status) VALUES ('a', 'b', 'accepted'), ('b', 'a', 'accepted'), ('c2', 'bot', 'accepted'), ('c2', 'a', 'pending')").await;
    d.sql("INSERT INTO rooms (id, kind, created_at) VALUES ('r', 'group', 0)").await;
    for (n, who, notify, at) in [(1, "a", 1, 0), (2, "a", 1, HOUR), (3, "a", 0, HOUR), (4, "bot", 1, HOUR), (5, "b", 1, -1)] {
        d.sql(&format!("INSERT INTO envelopes (room_id, n, id, sender_id, device, bytes, notify, created_at) VALUES ('r', {n}, 'e{n}', '{who}', '', x'00', {notify}, {})", FIFTH + at)).await;
    }
    d.look(FIFTH + 3 * HOUR).await;
    for (item, wanted) in [
        ("新しい登録", 1), ("退会", 1), ("登録している人", 3), ("使った人", 2), ("7日間に使った人", 3), ("30日間に使った人", 3),
        ("友だちがいる人", 2), ("送られたメッセージ", 2), ("メッセージを送った人", 1), ("通報", 0), ("未対応の通報", 0),
    ] {
        assert_eq!(d.at("2027-01-05", item), Some(wanted), "{item}");
    }
    // What can still be counted is also there for the days before, from the first person on.
    assert_eq!((d.at("2027-01-04", "新しい登録"), d.at("2027-01-04", "送られたメッセージ")), (Some(1), Some(1)));
    assert_eq!((d.at("2026-12-27", "新しい登録"), d.at("2026-12-26", "新しい登録")), (Some(2), None));
    assert_eq!(d.at("2027-01-04", "使った人"), None, "nobody knows that any more");
}

#[tokio::test]
async fn who_came_back_is_told_when_that_day_is_over() {
    let d = Desk::open(true).await;
    for id in ["a", "b", "c"] {
        d.person(id, "human", FIFTH + HOUR).await;
    }
    d.seen("a", FIFTH + DAY + 10 * HOUR).await;
    let last = FIFTH + 2 * DAY - 10_000;
    d.look(last - 2 * HOUR).await;
    // In the last hour, but before the last look.
    d.seen("b", last - 1000).await;
    d.look(last).await;
    assert_eq!(d.at("2027-01-06", "使った人"), Some(2));
    assert_eq!(d.at("2027-01-05", "翌日も使った人"), None, "the day is not over");
    // By now b has been seen on the seventh, which must not take the sixth back.
    d.seen("b", last + HOUR).await;
    d.look(last + HOUR).await;
    assert_eq!((d.at("2027-01-05", "翌日の対象"), d.at("2027-01-05", "翌日も使った人")), (Some(3), Some(2)));
    assert_eq!((d.at("2027-01-06", "使った人"), d.at("2027-01-07", "使った人")), (Some(2), Some(1)));
    assert_eq!(d.at("2027-01-05", "7日後の対象"), None);
}

#[tokio::test]
async fn a_report_is_open_until_it_is_dismissed_or_leads_to_a_suspension() {
    let d = Desk::open(true).await;
    d.person("a", "human", FIFTH - 3 * DAY).await;
    for (id, age) in [("old", 25), ("new", 2), ("done", 30), ("lifted", 30)] {
        d.sql(&format!("INSERT INTO reports (id, reporter, reported, reason, messages, created_at) VALUES ('{id}', 'a', 'a', 'abuse', '[]', {})", FIFTH + 5 * HOUR - age * HOUR)).await;
    }
    for (id, kind) in [("done", "dismiss"), ("lifted", "lift")] {
        d.sql(&format!("INSERT INTO report_actions (report_id, subject, operator, kind, note, created_at) VALUES ('{id}', 'a', 'o', '{kind}', '', 0)")).await;
    }
    d.look(FIFTH + 5 * HOUR).await;
    assert_eq!((d.at("2027-01-05", "通報"), d.at("2027-01-05", "未対応の通報"), d.at("2027-01-05", "24時間を過ぎた通報")), (Some(1), Some(3), Some(2)));
}

#[tokio::test]
async fn only_what_changed_is_sent_and_nothing_is_lost() {
    let d = Desk::open(true).await;
    d.person("a", "human", FIFTH).await;
    *d.field.broken.lock().unwrap() = true;
    figures_at(&d.state, FIFTH + HOUR).await.unwrap_err();
    *d.field.broken.lock().unwrap() = false;
    // Not counted again so soon, but sent.
    d.person("b", "human", FIFTH + HOUR).await;
    d.look(FIFTH + HOUR + 60_000).await;
    assert_eq!(d.at("2027-01-05", "新しい登録"), Some(1));
    d.look(FIFTH + HOUR + 120_000).await;
    assert_eq!(d.field.sizes.lock().unwrap().len(), 1, "nothing is new");
    d.look(FIFTH + 2 * HOUR).await;
    assert_eq!(d.at("2027-01-05", "新しい登録"), Some(2));
    assert_eq!(d.field.sizes.lock().unwrap()[1], 5, "sign-ups, members, and who used it in 1, 7 and 30 days");
}

#[tokio::test]
async fn without_field_nothing_is_counted() {
    let d = Desk::open(false).await;
    d.person("a", "human", FIFTH).await;
    d.look(FIFTH + HOUR).await;
    let n: i64 = db::query_scalar("SELECT COUNT(*) FROM figures").fetch_one(&d.state.db).await.unwrap();
    assert_eq!((n, d.field.sizes.lock().unwrap().len()), (0, 0));
}
