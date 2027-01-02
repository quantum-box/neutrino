use axum::{
    extract::{Path, Request, State as Ctx},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use crate::db::{self, Conn};
use uuid::Uuid;

use crate::{
    accounts::{self, Human, Me},
    clock, envelopes,
    hub::Event,
    invites, member,
    now_ms,
    operators::{self, may_reach_others},
    push,
    store::{self, Room, User},
    State,
};

pub struct ApiError(pub StatusCode, pub &'static str);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<db::Error> for ApiError {
    fn from(error: db::Error) -> Self {
        tracing::error!(%error, "database");
        Self(StatusCode::INTERNAL_SERVER_ERROR, "サーバーで問題が起きました")
    }
}

pub type Api<T> = Result<Json<T>, ApiError>;

pub fn bad(text: &'static str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, text)
}
pub fn missing(text: &'static str) -> ApiError {
    ApiError(StatusCode::NOT_FOUND, text)
}
pub fn forbidden(text: &'static str) -> ApiError {
    ApiError(StatusCode::FORBIDDEN, text)
}

pub fn app(state: State) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/v1/methods", get(accounts::methods))
        .route("/v1/phone", post(accounts::send_code))
        .route("/v1/phone/check", post(accounts::check_code))
        .route("/v1/apple/nonce", post(accounts::nonce))
        .route("/v1/apple", post(accounts::check_apple))
        .route("/v1/google/nonce", post(accounts::nonce))
        .route("/v1/google", post(accounts::check_google))
        .route("/v1/member/start", post(member::start))
        .route("/callback", get(member::callback))
        .route("/v1/member/finish", post(member::finish))
        .route("/v1/member/account", get(member::account))
        .route("/v1/member/recheck", post(member::recheck))
        .route("/v1/separate", post(accounts::separate))
        .route("/v1/signup", post(accounts::signup))
        .route("/v1/signup/check", post(accounts::check_free))
        .route("/v1/signin", post(accounts::signin))
        .route("/v1/logout", post(accounts::logout))
        .route("/v1/logins", post(accounts::add_login))
        .route("/v1/keys", get(accounts::keys))
        .route("/v1/keys/list", put(accounts::put_list))
        .route("/v1/keys/sealed", put(accounts::put_sealed))
        .route("/v1/find", post(crate::history::find))
        .route("/v1/return", post(accounts::come_back))
        .route("/v1/me", delete(accounts::ask_delete))
        .route("/v1/me/stay", post(accounts::stay))
        .route("/v1/history", get(crate::history::state))
        .route("/v1/history/mailbox", put(crate::history::put_mailbox))
        .route("/v1/history/box", put(crate::history::put_first_box))
        .route("/v1/history/{log}", post(crate::history::begin))
        .route("/v1/history/{log}/chunks", get(crate::history::chunks).post(crate::history::add))
        .route("/v1/history/{log}/switch", post(crate::history::switch))
        .route("/v1/history/{log}/parcels", put(crate::history::put_parcels))
        .route("/v1/restart", post(accounts::ask_restart).delete(accounts::cancel_restart))
        .route("/v1/restart/finish", post(accounts::finish_restart))
        .route("/v1/home", get(home))
        .route("/v1/friends", post(add_friend))
        .route("/v1/friends/{id}", delete(remove_friend))
        .route("/v1/friends/{id}/accept", post(accept_friend))
        .route("/v1/users/{handle}", get(find_user))
        .route("/v1/joined/{id}", delete(invites::seen))
        .route("/v1/invite", get(invites::mine).delete(invites::renew))
        .route("/v1/invites/{code}", get(invites::show))
        .route("/v1/invites/{code}/accept", post(invites::accept))
        .route("/i/{code}", get(invites::page))
        .route("/d", get(crate::links::device))
        .route("/b", get(crate::links::bot))
        .route("/.well-known/apple-app-site-association", get(crate::links::apple))
        .route("/.well-known/assetlinks.json", get(crate::links::android))
        .route("/v1/rooms/{id}/read", post(read))
        .route("/v1/rooms/{id}/mute", put(push::mute).delete(push::unmute))
        .route("/v1/push", put(push::register).delete(push::unregister))
        .route("/v1/assist", post(crate::assist::assist))
        .route("/v1/stickers", get(crate::painter::about))
        .route("/v1/stickers/sets", post(crate::painter::order))
        .route("/v1/stickers/sets/{id}", get(crate::painter::progress).delete(crate::painter::clear))
        .route("/v1/stickers/sets/{id}/{n}", get(crate::painter::fetch))
        .route("/v1/bots", post(crate::bots::create))
        .route("/v1/bots/nonce", post(accounts::nonce))
        .route("/v1/bots/signin", post(crate::bots::signin))
        .route("/v1/mls/look", get(envelopes::look))
        .route("/v1/mls/rooms/{id}", post(envelopes::create))
        .route("/v1/mls/rooms/{id}/envelopes", get(envelopes::after).post(envelopes::post))
        .route("/v1/mls/rooms/{id}/info", get(envelopes::info).put(envelopes::put_info))
        .route("/v1/mls/rooms/{id}/files/{file}", get(crate::files::get).put(crate::files::put).delete(crate::files::remove).layer(axum::extract::DefaultBodyLimit::max(crate::files::MOST_BYTES)))
        .route("/v1/mls/rooms/{id}/signals", post(crate::calls::signal))
        .route("/v1/calls/servers", get(crate::calls::servers))
        .route("/v1/mls/welcomes/{id}", delete(envelopes::drop_welcome))
        .route("/v1/mls/packages", post(envelopes::put_package))
        .route("/v1/mls/devices/{key}/package", post(envelopes::take_package))
        .route("/v1/mls/people/{id}/list", get(envelopes::list))
        .route("/v1/ledger", post(crate::ledger::ask))
        .route("/v1/reports", post(report))
        .route("/v1/ws", get(crate::live::socket))
        .layer(axum::middleware::from_fn_with_state(state.clone(), read_first))
        .with_state(state)
}

const MOST_BYTES: usize = 1 << 20;
const READ_WITHIN: std::time::Duration = std::time::Duration::from_secs(20);

/// Takes in the whole request before anyone looks at who sent it. Otherwise a removed device could
/// be let in, and act much later by sending the rest slowly. The answer is worked out on a task of
/// its own, so that hanging up never leaves a change half done or untold.
async fn read_first(Ctx(state): Ctx<State>, request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();
    let (within, most) = if crate::files::is_upload(&parts) { (crate::files::READ_WITHIN, crate::files::MOST_BYTES) } else { (READ_WITHIN, MOST_BYTES) };
    match clock::within(within, axum::body::to_bytes(body, most)).await {
        Some(Ok(bytes)) => clock::spawn(async move {
            let _busy = state.tasks.begin();
            next.run(Request::from_parts(parts, bytes.into())).await
        })
            .await
            .unwrap_or_else(|_| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "サーバーで問題が起きました").into_response()),
        Some(Err(_)) => ApiError(StatusCode::PAYLOAD_TOO_LARGE, "送る内容が大きすぎます").into_response(),
        None => ApiError(StatusCode::REQUEST_TIMEOUT, "時間がかかりすぎました。もう一度お試しください").into_response(),
    }
}

// ---- names ----

pub fn check_handle(handle: &str) -> Result<(), ApiError> {
    let ok = (3..=20).contains(&handle.len())
        && handle.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if ok { Ok(()) } else { Err(bad("ID は英小文字・数字・_ の3〜20文字にしてください")) }
}

pub fn check_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    if (1..=30).contains(&name.chars().count()) { Ok(name) } else { Err(bad("名前は1〜30文字にしてください")) }
}

pub async fn insert_user(db: &mut Conn, user: &User) -> Result<(), ApiError> {
    let added = db::query(
        "INSERT OR IGNORE INTO users (id, handle, name, kind, owner_id, created_at) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&user.id)
    .bind(&user.handle)
    .bind(&user.name)
    .bind(&user.kind)
    .bind(&user.owner_id)
    .bind(now_ms())
    .execute(db)
    .await?
    .rows_affected();
    if added == 1 { Ok(()) } else { Err(ApiError(StatusCode::CONFLICT, "その ID は使われています")) }
}

// ---- home: everything the main screen needs ----

#[derive(Serialize)]
struct Home {
    me: User,
    friends: Vec<User>,
    requests: Vec<User>,
    /// Came in through my invite since I last looked.
    joined: Vec<User>,
    rooms: Vec<RoomView>,
    /// The signed device lists of everyone I share a room with or am friends with, and my own.
    lists: std::collections::HashMap<String, String>,
    /// Accounts in these rooms that are over, and under which one the person began anew.
    closed: std::collections::HashMap<String, Option<String>>,
}

#[derive(Serialize)]
struct RoomView {
    #[serde(flatten)]
    room: Room,
    members: Vec<User>,
    /// Last message each member has read, by user id.
    reads: std::collections::HashMap<String, i64>,
    unread: i64,
    muted: bool,
}

async fn home(Ctx(state): Ctx<State>, Me(me, _): Me) -> Api<Home> {
    let db = &state.db;
    if me.kind == "human" {
        let secretary: Option<i64> =
            db::query_scalar("SELECT 1 FROM rooms WHERE direct_key = 'secretary:' || ?").bind(&me.id).fetch_optional(db).await?;
        if secretary.is_none() {
            let mut tx = state.write().await?;
            store::desk(&mut tx, &me.id).await?;
            tx.commit().await?;
        }
    }
    let friends = db::query_as(
        "SELECT u.id, u.handle, u.name, u.kind, u.owner_id FROM users u JOIN friends f ON f.friend_id = u.id
         WHERE f.user_id = ? AND f.status = 'accepted' ORDER BY u.name",
    )
    .bind(&me.id)
    .fetch_all(db)
    .await?;
    let requests = db::query_as(
        "SELECT u.id, u.handle, u.name, u.kind, u.owner_id FROM users u JOIN friends f ON f.user_id = u.id
         WHERE f.friend_id = ? AND f.status = 'pending' ORDER BY u.name",
    )
    .bind(&me.id)
    .fetch_all(db)
    .await?;
    let joined = db::query_as(
        "SELECT u.id, u.handle, u.name, u.kind, u.owner_id FROM users u JOIN joined j ON j.friend_id = u.id
         WHERE j.user_id = ? ORDER BY u.name",
    )
    .bind(&me.id)
    .fetch_all(db)
    .await?;
    let mine: Vec<Room> = db::query_as(
        "SELECT r.id, r.kind, r.title FROM rooms r JOIN members m ON m.room_id = r.id WHERE m.user_id = ?
         ORDER BY r.created_at DESC",
    )
    .bind(&me.id)
    .fetch_all(db)
    .await?;
    let mut rooms = Vec::with_capacity(mine.len());
    for mut room in mine {
        // Whatever was said between people is sealed: neither names nor messages are known here.
        room.title.clear();
        let reads: std::collections::HashMap<String, i64> =
            db::query_as::<(String, i64)>("SELECT user_id, last_read FROM members WHERE room_id = ?")
                .bind(&room.id)
                .fetch_all(db)
                .await?
                .into_iter()
                .collect();
        let unread = envelopes::unread(&state, &room.id, &me.id).await?;
        let muted = db::query_scalar("SELECT EXISTS (SELECT 1 FROM muted WHERE user_id = ? AND room_id = ?)").bind(&me.id).bind(&room.id).fetch_one(db).await?;
        rooms.push(RoomView { muted, members: store::members(db, &room.id).await?, reads, unread, room });
    }
    let lists = db::query_as::<(String, String)>(
        "SELECT user_id, list FROM lists WHERE user_id = ?
         OR user_id IN (SELECT friend_id FROM friends WHERE user_id = ? AND status = 'accepted')
         OR user_id IN (SELECT o.user_id FROM members m JOIN members o ON o.room_id = m.room_id WHERE m.user_id = ?)",
    )
    .bind(&me.id)
    .bind(&me.id)
    .bind(&me.id)
    .fetch_all(db)
    .await?
    .into_iter()
    .collect();
    let closed = db::query_as::<(String, Option<String>)>(
        "SELECT DISTINCT u.id, u.successor FROM users u JOIN members o ON o.user_id = u.id JOIN members m ON m.room_id = o.room_id WHERE m.user_id = ? AND u.closed_at > 0",
    )
    .bind(&me.id)
    .fetch_all(db)
    .await?
    .into_iter()
    .collect();
    Ok(Json(Home { me, friends, requests, joined, rooms, lists, closed }))
}

// ---- friends ----

#[derive(Deserialize)]
struct AddFriend {
    handle: String,
}

/// Someone found by ID or invite, and how they stand to the person asking.
#[derive(Serialize)]
pub struct Found {
    user: User,
    /// self, friends, asked (I asked them), asking (they asked me) or none.
    status: &'static str,
    /// Their signed device list, to compare with the fingerprint in their QR code.
    list: Option<String>,
}

pub async fn found(state: &State, me: &User, user: User) -> Result<Found, ApiError> {
    let asked = |from: String, to: String| async move {
        db::query_scalar::<String>("SELECT status FROM friends WHERE user_id = ? AND friend_id = ?")
            .bind(from)
            .bind(to)
            .fetch_optional(&state.db)
            .await
    };
    let status = if user.id == me.id {
        "self"
    } else {
        match asked(me.id.clone(), user.id.clone()).await?.as_deref() {
            Some("accepted") => "friends",
            Some(_) => "asked",
            None if asked(user.id.clone(), me.id.clone()).await?.is_some() => "asking",
            None => "none",
        }
    };
    Ok(Found { list: accounts::my_list(&state.db, &user.id).await?, user, status })
}

const SEARCHES_PER_MINUTE: u32 = 30;

/// Counts one more look for an ID by this account, which may not exist yet.
pub fn count_search(state: &State, account: &str) -> Result<(), ApiError> {
    let minute = now_ms() / 60_000;
    let mut searches = state.searches.lock().unwrap();
    searches.retain(|_, (at, _)| *at == minute);
    let (_, count) = searches.entry(account.to_owned()).or_insert((minute, 0));
    *count += 1;
    if *count > SEARCHES_PER_MINUTE {
        return Err(ApiError(StatusCode::TOO_MANY_REQUESTS, "検索が多すぎます。1分ほど待ってからお試しください"));
    }
    Ok(())
}

async fn by_handle(state: &State, me: &User, handle: &str) -> Result<User, ApiError> {
    count_search(state, &me.id)?;
    db::query_as(
        "SELECT id, handle, name, kind, owner_id FROM users WHERE handle = ?
         AND kind = 'human'",
    )
    .bind(handle.trim().trim_start_matches('@').to_lowercase())
    .fetch_optional(&state.db)
    .await?
    .ok_or(missing("その ID の人は見つかりません"))
}

async fn find_user(Ctx(state): Ctx<State>, Human(me): Human, Path(handle): Path<String>) -> Api<Found> {
    let user = by_handle(&state, &me, &handle).await?;
    Ok(Json(found(&state, &me, user).await?))
}

async fn add_friend(Ctx(state): Ctx<State>, Human(me): Human, Json(input): Json<AddFriend>) -> Api<Value> {
    may_reach_others(&mut *state.db.acquire().await?, &me.id).await?;
    let other = by_handle(&state, &me, &input.handle).await?;
    if other.id == me.id {
        return Err(bad("これはあなたの ID です"));
    }
    if store::are_friends(&state.db, &me.id, &other.id).await? {
        return Err(bad("すでに友だちです"));
    }
    if befriend(&state, &me.id, &other.id).await? {
        return Ok(Json(json!({ "status": "accepted" })));
    }
    ask(&state, &me.id, &other.id).await?;
    Ok(Json(json!({ "status": "pending" })))
}

/// Leaves a friend request for `other` to answer.
pub async fn ask(state: &State, me: &str, other: &str) -> db::Result<()> {
    db::query("INSERT OR IGNORE INTO friends (user_id, friend_id, status) VALUES (?, ?, 'pending')")
        .bind(me)
        .bind(other)
        .execute(&state.db)
        .await?;
    state.hub.send(other, Event::Refresh);
    Ok(())
}

async fn accept_friend(Ctx(state): Ctx<State>, Human(me): Human, Path(id): Path<String>) -> Api<Value> {
    may_reach_others(&mut *state.db.acquire().await?, &me.id).await?;
    if befriend(&state, &me.id, &id).await? { Ok(Json(json!({}))) } else { Err(missing("友だち申請がありません")) }
}

/// Accepts the request `other` sent to `me`. False when there is none.
async fn befriend(state: &State, me: &str, other: &str) -> db::Result<bool> {
    let mut tx = state.write().await?;
    if !settle(&mut tx, me, other).await? {
        return Ok(false);
    }
    tx.commit().await?;
    introduce(state, me, other);
    Ok(true)
}

/// Accepts a waiting request inside a transaction from `State::write`.
pub async fn settle(tx: &mut Conn, me: &str, other: &str) -> db::Result<bool> {
    let accepted = db::query(
        "UPDATE friends SET status = 'accepted' WHERE user_id = ? AND friend_id = ? AND status = 'pending'",
    )
    .bind(other)
    .bind(me)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if accepted > 0 {
        connect(tx, me, other).await?;
    }
    Ok(accepted > 0)
}

/// Makes two users friends with a chat, whatever stood between them before.
pub async fn connect(tx: &mut Conn, a: &str, b: &str) -> db::Result<()> {
    db::query("INSERT INTO friends (user_id, friend_id, status) VALUES (?, ?, 'accepted'), (?, ?, 'accepted')
                 ON CONFLICT DO UPDATE SET status = 'accepted'")
        .bind(a)
        .bind(b)
        .bind(b)
        .bind(a)
        .execute(&mut *tx)
        .await?;
    db::query("DELETE FROM removals WHERE (user_id = ? AND friend_id = ?) OR (user_id = ? AND friend_id = ?)")
        .bind(a)
        .bind(b)
        .bind(b)
        .bind(a)
        .execute(&mut *tx)
        .await?;
    let key = if a < b { format!("{a}:{b}") } else { format!("{b}:{a}") };
    store::create_room(tx, "direct", "", Some(&key), &[a, b]).await?;
    Ok(())
}

/// Tells the devices of two new friends.
pub fn introduce(state: &State, a: &str, b: &str) {
    state.hub.send(a, Event::Refresh);
    state.hub.send(b, Event::Refresh);
}

/// Ends a friendship or turns down a request. Neither side can then message the other directly.
/// A bot has nobody else, so it ends with it.
async fn remove_friend(Ctx(state): Ctx<State>, Human(me): Human, Path(id): Path<String>) -> Api<Value> {
    let mut tx = state.write().await?;
    let removed = db::query("DELETE FROM friends WHERE (user_id = ? AND friend_id = ?) OR (user_id = ? AND friend_id = ?)")
        .bind(&me.id)
        .bind(&id)
        .bind(&id)
        .bind(&me.id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    db::query("DELETE FROM joined WHERE (user_id = ? AND friend_id = ?) OR (user_id = ? AND friend_id = ?)")
        .bind(&me.id)
        .bind(&id)
        .bind(&id)
        .bind(&me.id)
        .execute(&mut *tx)
        .await?;
    if removed > 0 {
        db::query("INSERT OR IGNORE INTO removals (user_id, friend_id) VALUES (?, ?)")
            .bind(&me.id)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
    }
    let mine: bool = db::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = ? AND kind = 'bot' AND owner_id = ?)").bind(&id).bind(&me.id).fetch_one(&mut *tx).await?;
    if mine {
        accounts::close(&mut tx, &id, None).await?;
    }
    tx.commit().await?;
    if mine {
        state.hub.hang_up_all(&id);
    }
    state.hub.send(&me.id, Event::Refresh);
    state.hub.send(&id, Event::Refresh);
    Ok(Json(json!({})))
}

// ---- rooms and messages ----

pub async fn my_room(state: &State, room_id: &str, me: &User) -> Result<Room, ApiError> {
    store::room_for(&state.db, room_id, &me.id).await?.ok_or(missing("トークが見つかりません"))
}

#[derive(Deserialize)]
struct Report {
    user_id: String,
    room_id: Option<String>,
    reason: String,
    /// The messages the person picked, as their device shows them. Nothing else is sent along.
    #[serde(default)]
    messages: Vec<Reported>,
}

#[derive(Serialize, Deserialize)]
struct Reported {
    body: String,
    created_at: i64,
}

/// The only way in which something from a chat gets here in the open: someone chose to show it.
async fn report(Ctx(state): Ctx<State>, Human(me): Human, Json(input): Json<Report>) -> Api<Value> {
    let long = |t: &str, most: usize| t.chars().count() > most;
    if !["spam", "abuse", "fraud", "other"].contains(&input.reason.as_str()) || input.messages.len() > 20 || input.room_id.as_deref().is_some_and(|r| long(r, 64)) || input.messages.iter().any(|m| long(&m.body, 5000)) {
        return Err(bad("通報の内容を確認してください"));
    }
    let known: bool = db::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = ?)").bind(&input.user_id).fetch_one(&state.db).await?;
    if !known || input.user_id == me.id {
        return Err(missing("ユーザーが見つかりません"));
    }
    let today: i64 = db::query_scalar("SELECT COUNT(*) FROM reports WHERE reporter = ? AND created_at > ?")
        .bind(&me.id)
        .bind(now_ms() - 24 * 3600 * 1000)
        .fetch_one(&state.db)
        .await?;
    if today >= 30 {
        return Err(ApiError(StatusCode::TOO_MANY_REQUESTS, "通報が続いています。明日またお試しください"));
    }
    db::query("INSERT INTO reports (id, reporter, reported, room_id, reason, messages, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(Uuid::new_v4().to_string())
        .bind(&me.id)
        .bind(&input.user_id)
        .bind(&input.room_id)
        .bind(&input.reason)
        .bind(serde_json::to_string(&input.messages).map_err(|_| bad("通報の内容を確認してください"))?)
        .bind(now_ms())
        .execute(&state.db)
        .await?;
    // The report is in, whatever becomes of this.
    if let Err(error) = operators::tell(&state).await {
        tracing::error!(%error, "telling the operators");
    }
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct ReadUpTo {
    seq: i64,
}

async fn read(Ctx(state): Ctx<State>, Me(me, device): Me, Path(id): Path<String>, Json(input): Json<ReadUpTo>) -> Api<Value> {
    my_room(&state, &id, &me).await?;
    store::mark_read(&state, &id, &me.id, device.as_deref(), input.seq).await?;
    Ok(Json(json!({})))
}
