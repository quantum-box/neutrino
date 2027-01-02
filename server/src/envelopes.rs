//! The delivery service for encrypted rooms: puts sealed envelopes in one order and hands them
//! out. It holds no keys. Devices check everything themselves, so the rules here only keep honest
//! devices in step and strangers out. The prototype's stand-in (`e2ee/src/server.rs`) has the same.
use axum::{
    extract::{Path, Query, State as Ctx},
    http::StatusCode,
    Json,
};
use base64::{prelude::BASE64_STANDARD, Engine};
use openmls::prelude::{tls_codec::Deserialize as _, ContentType, MlsMessageIn, ProtocolMessage};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use crate::db::{self, Conn};

use crate::{
    accounts::{still_active, Me},
    api::{bad, forbidden, missing, Api, ApiError},
    hub::Event,
    now_ms,
    operators::may_reach_others,
    State,
};

/// How many envelopes a device gets at once.
const BATCH: i64 = 500;
/// One-time packages a device may leave here.
const MOST_PACKAGES: i64 = 200;
const MOST_PEOPLE: usize = 100;

fn bytes(text: &str) -> Result<Vec<u8>, ApiError> {
    BASE64_STANDARD.decode(text).map_err(|_| bad("形式が正しくありません"))
}

fn text(bytes: &[u8]) -> String {
    BASE64_STANDARD.encode(bytes)
}

fn device(me: &Me) -> Result<&str, ApiError> {
    me.1.as_deref().ok_or(forbidden("この端末では使えません"))
}

async fn member(tx: &mut Conn, room: &str, user: &str) -> db::Result<bool> {
    db::query_scalar("SELECT EXISTS (SELECT 1 FROM members WHERE room_id = ? AND user_id = ?)").bind(room).bind(user).fetch_one(tx).await
}

/// `ours`: this device is the one to make the room's keys. Asking again gives the same answer.
/// Whoever comes second waits for an invitation. If the maker's device is gone before it made
/// anything, another one may.
pub async fn create(Ctx(state): Ctx<State>, me: Me, Path(room): Path<String>) -> Api<Value> {
    let device = device(&me)?;
    let mut tx = state.write().await?;
    still_active(&mut tx, &me.1).await?;
    let known: Option<String> = db::query_scalar("SELECT kind FROM rooms WHERE id = ?").bind(&room).fetch_optional(&mut *tx).await?;
    match known.as_deref() {
        // A bot is only ever alone with its owner.
        None if me.0.kind != "human" => return Err(missing("トークが見つかりません")),
        None => {
            // Chosen by the device. Nobody else can guess it and take it first.
            if room.len() != 32 || !room.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
                return Err(bad("トークの番号が正しくありません"));
            }
            may_reach_others(&mut tx, &me.0.id).await?;
            db::query("INSERT INTO rooms (id, kind, created_at) VALUES (?, 'group', ?)").bind(&room).bind(now_ms()).execute(&mut *tx).await?;
            db::query("INSERT INTO members (room_id, user_id) VALUES (?, ?)").bind(&room).bind(&me.0.id).execute(&mut *tx).await?;
        }
        Some("direct" | "group" | "secretary") if member(&mut tx, &room, &me.0.id).await? => {}
        _ => return Err(missing("トークが見つかりません")),
    }
    let ours = db::query(
        "UPDATE rooms SET maker = ? WHERE id = ? AND epoch = 0 AND info IS NULL
         AND NOT EXISTS (SELECT 1 FROM envelopes WHERE room_id = ?)
         AND (maker IS NULL OR maker = ? OR NOT EXISTS (SELECT 1 FROM devices WHERE key = maker AND active = 1))",
    )
    .bind(device)
    .bind(&room)
    .bind(&room)
    .bind(device)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    let maker: Option<String> = db::query_scalar("SELECT maker FROM rooms WHERE id = ?").bind(&room).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ours": ours || maker.as_deref() == Some(device) })))
}

#[derive(Deserialize)]
pub struct Post {
    id: String,
    bytes: String,
    /// With a change: everyone who is in the room afterwards.
    people: Option<Vec<String>>,
    /// For the devices being added: their keys, and one invitation for all of them.
    #[serde(default)]
    devices: Vec<String>,
    welcome: Option<String>,
    /// With a change: the public facts that go with it.
    info: Option<String>,
    /// Whether to count it as unread and ring the phones.
    #[serde(default)]
    notify: bool,
    /// Somebody calls with this, and it is the number of the call: phones ring differently for that.
    call: Option<String>,
}

pub async fn post(Ctx(state): Ctx<State>, me: Me, Path(room): Path<String>, Json(new): Json<Post>) -> Api<Value> {
    let device = device(&me)?;
    if new.id.is_empty() || new.id.len() > 64 {
        return Err(bad("メッセージの番号が正しくありません"));
    }
    if new.call.as_ref().is_some_and(|c| !new.notify || !crate::calls::is_id(c)) {
        return Err(bad("通話の番号が正しくありません"));
    }
    let sealed = bytes(&new.bytes)?;
    let message: ProtocolMessage = MlsMessageIn::tls_deserialize_exact(&sealed)
        .ok()
        .and_then(|m| m.try_into_protocol_message().ok())
        .ok_or(bad("形式が正しくありません"))?;
    let commit = match message.content_type() {
        ContentType::Commit => true,
        ContentType::Application => false,
        ContentType::Proposal => return Err(bad("形式が正しくありません")),
    };
    if message.group_id().as_slice() != room.as_bytes() {
        return Err(bad("別のトーク宛てです"));
    }
    let epoch = message.epoch().as_u64() as i64;
    let (welcome, info) = (new.welcome.as_deref().map(bytes).transpose()?, new.info.as_deref().map(bytes).transpose()?);
    // Whoever changes the room is still in it afterwards.
    if new.people.as_ref().is_some_and(|p| !commit || p.len() > MOST_PEOPLE || !p.contains(&me.0.id)) || (commit && new.notify) {
        return Err(bad("変更の内容が正しくありません"));
    }

    let mut tx = state.write().await?;
    let done: Option<(i64, String)> =
        db::query_as("SELECT n, device FROM envelopes WHERE room_id = ? AND id = ?").bind(&room).bind(&new.id).fetch_optional(&mut *tx).await?;
    if let Some((n, _)) = done.as_ref().filter(|(_, by)| by == device) {
        return Ok(Json(json!({ "result": "accepted", "n": n })));
    }
    let refused = Ok(Json(json!({ "result": "refused" })));
    if done.is_some() || still_active(&mut tx, &me.1).await.is_err() || !member(&mut tx, &room, &me.0.id).await? {
        return refused;
    }
    let (kind, now): (String, i64) = db::query_as("SELECT kind, epoch FROM rooms WHERE id = ?").bind(&room).fetch_one(&mut *tx).await?;
    let before: Vec<String> = db::query_scalar("SELECT user_id FROM members WHERE room_id = ?").bind(&room).fetch_all(&mut *tx).await?;
    // Their devices may still come and go. The server cannot tell what a message is, so while
    // suspended a person cannot say goodbye to a group either.
    let mut reaches_others = if commit { new.people.iter().flatten().any(|p| !before.contains(p)) } else { kind != "secretary" };
    if let Some(people) = &new.people {
        for gone in before.iter().filter(|b| !people.contains(b)) {
            // Devices take out by themselves whoever has said goodbye or whose account is over.
            // The apps name a goodbye like this, and nobody says anything after it.
            let leaving: bool = db::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM users WHERE id = ? AND closed_at > 0)
                 OR COALESCE((SELECT id LIKE 'leave-%' FROM envelopes WHERE room_id = ? AND sender_id = ? ORDER BY n DESC LIMIT 1), 0)",
            )
            .bind(gone)
            .bind(&room)
            .bind(gone)
            .fetch_one(&mut *tx)
            .await?;
            reaches_others |= !leaving;
        }
    }
    if reaches_others {
        may_reach_others(&mut tx, &me.0.id).await?;
    }
    // Their keys may still change: each has to be able to bring in or remove their own devices.
    if kind == "direct" && !commit {
        let friends: bool = db::query_scalar(
            "SELECT NOT EXISTS (SELECT 1 FROM members m WHERE m.room_id = ? AND m.user_id <> ? AND NOT EXISTS
             (SELECT 1 FROM friends f WHERE f.user_id = ? AND f.friend_id = m.user_id AND f.status = 'accepted'))",
        )
        .bind(&room)
        .bind(&me.0.id)
        .bind(&me.0.id)
        .fetch_one(&mut *tx)
        .await?;
        if !friends {
            return Err(forbidden("友だちではないため送れません"));
        }
    }
    if epoch != now {
        return Ok(Json(json!({ "result": "stale" })));
    }
    if let Some(people) = &new.people {
        for id in people.iter().filter(|p| !before.contains(p)) {
            let friend: bool = db::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM friends f JOIN users u ON u.id = f.friend_id
                 WHERE f.user_id = ? AND f.friend_id = ? AND f.status = 'accepted' AND u.kind = 'human')",
            )
            .bind(&me.0.id)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if kind != "group" || !friend {
                return Err(forbidden("友だちだけを追加できます"));
            }
        }
    }
    let n: i64 = db::query_scalar("SELECT COALESCE(MAX(n), 0) + 1 FROM envelopes WHERE room_id = ?").bind(&room).fetch_one(&mut *tx).await?;
    db::query("INSERT INTO envelopes (room_id, n, id, sender_id, device, bytes, notify, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(&room)
        .bind(n)
        .bind(&new.id)
        .bind(&me.0.id)
        .bind(device)
        .bind(&sealed)
        .bind(new.notify)
        .bind(now_ms())
        .execute(&mut *tx)
        .await?;
    let mut told = before.clone();
    if commit {
        db::query("UPDATE rooms SET epoch = epoch + 1 WHERE id = ?").bind(&room).execute(&mut *tx).await?;
        if let Some(info) = info {
            db::query("UPDATE rooms SET info = ?, info_epoch = epoch WHERE id = ?").bind(info).bind(&room).execute(&mut *tx).await?;
        }
        if let Some(people) = &new.people {
            // The two of a direct chat stay, whatever happens to the keys.
            for gone in before.iter().filter(|b| kind == "group" && !people.contains(b)) {
                db::query("DELETE FROM members WHERE room_id = ? AND user_id = ?").bind(&room).bind(gone).execute(&mut *tx).await?;
                db::query("INSERT INTO exits (room_id, user_id, n) VALUES (?, ?, ?) ON CONFLICT DO UPDATE SET n = excluded.n").bind(&room).bind(gone).bind(n).execute(&mut *tx).await?;
            }
            for id in people.iter().filter(|p| !before.contains(p)) {
                // What was said before they came is not theirs to read, so it is not unread either.
                db::query("INSERT OR IGNORE INTO members (room_id, user_id, last_read) VALUES (?, ?, ?)").bind(&room).bind(id).bind(n).execute(&mut *tx).await?;
                db::query("DELETE FROM exits WHERE room_id = ? AND user_id = ?").bind(&room).bind(id).execute(&mut *tx).await?;
                // The app mutes a chat that its owner leaves. Now they are asked anew.
                db::query("DELETE FROM muted WHERE room_id = ? AND user_id = ?").bind(&room).bind(id).execute(&mut *tx).await?;
                told.push(id.clone());
            }
        }
        if let Some(welcome) = welcome {
            for key in &new.devices {
                db::query(
                    "INSERT INTO welcomes (device, room_id, n, bytes) SELECT d.key, m.room_id, ?, ? FROM devices d
                     JOIN members m ON m.user_id = d.user_id AND m.room_id = ? WHERE d.key = ? AND d.active = 1",
                )
                .bind(n)
                .bind(&welcome)
                .bind(&room)
                .bind(key)
                .execute(&mut *tx)
                .await?;
            }
        }
    }
    if new.notify {
        db::query("UPDATE members SET last_read = MAX(last_read, ?) WHERE room_id = ? AND user_id = ?").bind(n).bind(&room).bind(&me.0.id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    for id in told {
        state.hub.send(&id, Event::Envelope { room_id: room.clone(), n });
        if commit {
            state.hub.send(&id, Event::Refresh);
        }
    }
    if new.notify {
        crate::push::ring(&state, &room, n, &me.0.id, new.call.filter(|_| kind == "direct" && me.0.kind == "human"));
        crate::push::read_elsewhere(&state, &me.0.id, Some(device), &room);
    }
    Ok(Json(json!({ "result": "accepted", "n": n })))
}

#[derive(Deserialize)]
pub struct After {
    after: i64,
}

#[derive(Serialize)]
pub struct Envelope {
    n: i64,
    id: String,
    bytes: String,
    /// When it arrived here. Devices show it, but do not rely on it.
    at: i64,
    /// Who brought it, and whether it was worth a notice: for a device that cannot open it.
    sender: String,
    notify: bool,
}

pub async fn after(Ctx(state): Ctx<State>, me: Me, Path(room): Path<String>, Query(q): Query<After>) -> Api<Vec<Envelope>> {
    device(&me)?;
    let mut tx = state.db.acquire().await?;
    if !member(&mut tx, &room, &me.0.id).await? {
        // Someone who was removed may still read up to that, which is how their device learns of it.
        let until: Option<i64> =
            db::query_scalar("SELECT n FROM exits WHERE room_id = ? AND user_id = ?").bind(&room).bind(&me.0.id).fetch_optional(&mut *tx).await?;
        let Some(until) = until else { return Err(missing("トークが見つかりません")) };
        return Ok(Json(read(&mut tx, &room, q.after, until).await?));
    }
    Ok(Json(read(&mut tx, &room, q.after, i64::MAX).await?))
}

async fn read(tx: &mut Conn, room: &str, after: i64, until: i64) -> db::Result<Vec<Envelope>> {
    let rows: Vec<(i64, String, Vec<u8>, i64, String, bool)> =
        db::query_as("SELECT n, id, bytes, created_at, sender_id, notify FROM envelopes WHERE room_id = ? AND n > ? AND n <= ? ORDER BY n LIMIT ?")
            .bind(room)
            .bind(after)
            .bind(until)
            .bind(BATCH)
            .fetch_all(tx)
            .await?;
    Ok(rows.into_iter().map(|(n, id, bytes, at, sender, notify)| Envelope { n, id, bytes: text(&bytes), at, sender, notify }).collect())
}

/// Where everything stands, in one answer: a device then only asks for rooms with something new.
pub async fn look(Ctx(state): Ctx<State>, me: Me) -> Api<Value> {
    let device = device(&me)?;
    let mut tx = state.db.acquire().await?;
    let rooms: Vec<(String, i64, i64, Option<i64>)> = db::query_as(
        "SELECT r.id, COALESCE((SELECT MAX(n) FROM envelopes e WHERE e.room_id = r.id), 0), r.epoch, r.info_epoch
         FROM rooms r JOIN members m ON m.room_id = r.id WHERE m.user_id = ?",
    )
    .bind(&me.0.id)
    .fetch_all(&mut *tx)
    .await?;
    let welcomes: Vec<(i64, String, i64, Vec<u8>)> =
        db::query_as("SELECT id, room_id, n, bytes FROM welcomes WHERE device = ? ORDER BY id").bind(device).fetch_all(&mut *tx).await?;
    let packages: Vec<i64> = db::query_scalar("SELECT expires FROM packages WHERE device = ? AND expires > ? ORDER BY expires")
        .bind(device)
        .bind(now_ms() / 1000)
        .fetch_all(&mut *tx)
        .await?;
    let closed: Vec<String> = db::query_scalar(
        "SELECT DISTINCT u.id FROM users u JOIN members o ON o.user_id = u.id JOIN members m ON m.room_id = o.room_id WHERE m.user_id = ? AND u.closed_at > 0",
    )
    .bind(&me.0.id)
    .fetch_all(&mut *tx)
    .await?;
    Ok(Json(json!({
        "rooms": rooms.into_iter().map(|(id, n, epoch, info)| (id, json!({ "n": n, "epoch": epoch, "info_epoch": info }))).collect::<serde_json::Map<_, _>>(),
        "welcomes": welcomes.into_iter().map(|(id, room, n, b)| json!({ "id": id, "room": room, "n": n, "bytes": text(&b) })).collect::<Vec<_>>(),
        "packages": packages,
        "closed": closed,
    })))
}

pub async fn drop_welcome(Ctx(state): Ctx<State>, me: Me, Path(id): Path<i64>) -> Api<Value> {
    db::query("DELETE FROM welcomes WHERE id = ? AND device = ?").bind(id).bind(device(&me)?).execute(&state.db).await?;
    Ok(Json(json!({})))
}

pub async fn info(Ctx(state): Ctx<State>, me: Me, Path(room): Path<String>) -> Api<Value> {
    device(&me)?;
    let found: Option<(i64, Option<Vec<u8>>)> = db::query_as(
        "SELECT r.epoch, IIF(r.info_epoch = r.epoch, r.info, NULL) FROM rooms r JOIN members m ON m.room_id = r.id WHERE r.id = ? AND m.user_id = ?",
    )
    .bind(&room)
    .bind(&me.0.id)
    .fetch_optional(&state.db)
    .await?;
    let (epoch, info) = found.ok_or(missing("トークが見つかりません"))?;
    Ok(Json(json!({ "epoch": epoch, "info": info.map(|i| text(&i)) })))
}

#[derive(Deserialize)]
pub struct Info {
    epoch: i64,
    info: String,
}

pub async fn put_info(Ctx(state): Ctx<State>, me: Me, Path(room): Path<String>, Json(new): Json<Info>) -> Api<Value> {
    device(&me)?;
    let info = bytes(&new.info)?;
    let mut tx = state.write().await?;
    db::query(
        "UPDATE rooms SET info = ?, info_epoch = epoch WHERE id = ? AND epoch = ?
         AND EXISTS (SELECT 1 FROM members WHERE room_id = ? AND user_id = ?)
         AND EXISTS (SELECT 1 FROM devices WHERE key = ? AND active = 1)",
    )
    .bind(info)
    .bind(&room)
    .bind(new.epoch)
    .bind(&room)
    .bind(&me.0.id)
    .bind(&me.1)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
pub struct Package {
    bytes: String,
    /// In seconds.
    expires: i64,
}

pub async fn put_package(Ctx(state): Ctx<State>, me: Me, Json(new): Json<Package>) -> Api<Value> {
    let device = device(&me)?;
    let sealed = bytes(&new.bytes)?;
    let mut tx = state.write().await?;
    let added = db::query(
        "INSERT INTO packages (user_id, device, bytes, expires) SELECT ?, ?, ?, ? WHERE (SELECT COUNT(*) FROM packages WHERE device = ?) < ?
         AND EXISTS (SELECT 1 FROM devices WHERE key = ? AND active = 1)",
    )
    .bind(&me.0.id)
    .bind(device)
    .bind(sealed)
    .bind(new.expires)
    .bind(device)
    .bind(MOST_PACKAGES)
    .bind(device)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    if added == 1 { Ok(Json(json!({}))) } else { Err(ApiError(StatusCode::CONFLICT, "これ以上は預けられません")) }
}

/// Whether `me` has any business with this person: themselves, a friend, or someone in the same room.
async fn acquainted(tx: &mut Conn, me: &str, other: &str) -> db::Result<bool> {
    if me == other {
        return Ok(true);
    }
    db::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM friends WHERE user_id = ? AND friend_id = ? AND status = 'accepted')
         OR EXISTS (SELECT 1 FROM members a JOIN members b ON b.room_id = a.room_id WHERE a.user_id = ? AND b.user_id = ?)",
    )
    .bind(me)
    .bind(other)
    .bind(me)
    .bind(other)
    .fetch_one(tx)
    .await
}

/// Whether they are or were in a room together. Whoever has left is still in what the others have
/// yet to read, and that cannot be judged without their devices.
async fn shared(tx: &mut Conn, me: &str, other: &str) -> db::Result<bool> {
    db::query_scalar(
        "WITH was(room_id, user_id) AS (SELECT room_id, user_id FROM members UNION ALL SELECT room_id, user_id FROM exits)
         SELECT EXISTS (SELECT 1 FROM was a JOIN was b ON b.room_id = a.room_id WHERE a.user_id = ? AND b.user_id = ?)",
    )
    .bind(me)
    .bind(other)
    .fetch_one(tx)
    .await
}

/// The widest circle: also someone who has asked to be friends, or was asked.
pub async fn has_to_do_with(tx: &mut Conn, me: &str, other: &str) -> db::Result<bool> {
    let asked: bool = db::query_scalar("SELECT EXISTS (SELECT 1 FROM friends WHERE (user_id = ? AND friend_id = ?) OR (user_id = ? AND friend_id = ?))")
        .bind(me)
        .bind(other)
        .bind(other)
        .bind(me)
        .fetch_one(&mut *tx)
        .await?;
    Ok(asked || acquainted(tx, me, other).await? || shared(tx, me, other).await?)
}

/// Each package is handed out once, and not after it has expired.
pub async fn take_package(Ctx(state): Ctx<State>, me: Me, Path(key): Path<String>) -> Api<Value> {
    device(&me)?;
    let mut tx = state.write().await?;
    let owner: Option<String> = db::query_scalar("SELECT user_id FROM devices WHERE key = ? AND active = 1").bind(&key).fetch_optional(&mut *tx).await?;
    let Some(owner) = owner else { return Ok(Json(json!({ "bytes": null }))) };
    if !acquainted(&mut tx, &me.0.id, &owner).await? {
        return Err(missing("端末が見つかりません"));
    }
    db::query("DELETE FROM packages WHERE device = ? AND expires <= ?").bind(&key).bind(now_ms() / 1000).execute(&mut *tx).await?;
    let taken: Option<(i64, Vec<u8>)> = db::query_as("SELECT id, bytes FROM packages WHERE device = ? ORDER BY id LIMIT 1").bind(&key).fetch_optional(&mut *tx).await?;
    if let Some((id, _)) = &taken {
        db::query("DELETE FROM packages WHERE id = ?").bind(*id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({ "bytes": taken.map(|(_, b)| text(&b)) })))
}

/// The signed device list of someone this person has to do with.
pub async fn list(Ctx(state): Ctx<State>, me: Me, Path(user): Path<String>) -> Api<Value> {
    device(&me)?;
    let mut tx = state.db.acquire().await?;
    if !shared(&mut tx, &me.0.id, &user).await? && !acquainted(&mut tx, &me.0.id, &user).await? {
        return Err(missing("ユーザーが見つかりません"));
    }
    let list: Option<String> = db::query_scalar("SELECT list FROM lists WHERE user_id = ?").bind(&user).fetch_optional(&mut *tx).await?;
    Ok(Json(json!({ "list": list })))
}

/// When a device is removed, what waits for it is of no more use.
pub async fn forget_device(tx: &mut Conn, key: &str) -> db::Result<()> {
    for query in ["DELETE FROM packages WHERE device = ?", "DELETE FROM mailboxes WHERE device = ?", "DELETE FROM welcomes WHERE device = ?"] {
        db::query(query).bind(key).execute(&mut *tx).await?;
    }
    crate::push::forget(tx, key).await
}

pub async fn unread(state: &State, room: &str, user: &str) -> db::Result<i64> {
    db::query_scalar(
        "SELECT COUNT(*) FROM envelopes WHERE room_id = ? AND notify = 1 AND sender_id <> ?
         AND created_at > (SELECT restarted_at FROM users WHERE id = ?)
         AND n > (SELECT last_read FROM members WHERE room_id = ? AND user_id = ?)",
    )
    .bind(room)
    .bind(user)
    .bind(user)
    .bind(room)
    .bind(user)
    .fetch_one(&state.db)
    .await
}
