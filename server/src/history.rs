//! A person's own copy of their conversations, sealed with a key that only their devices and
//! their recovery code have. It is one log of chunks. A device can replace it with a new one under
//! a new key, but only if nothing was added since it read the old one to its end.
use axum::{
    extract::{Path, Query, State as Ctx},
    http::StatusCode,
    Json,
};
use base64::{prelude::BASE64_STANDARD, Engine};
use keys::{hex, CodeBox, Mailbox, Parcel};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::db::{self, Conn};

use crate::{
    accounts::{still_active, Me},
    api::{bad, forbidden, missing, Api, ApiError},
    hub::Event,
    now_ms, State,
};

const MOST_BYTES: i64 = 300 << 20;
const MOST_AT_ONCE: usize = 2 << 20;
const MOST_IN_PARCEL: usize = 4096;
const MOST_PARCELS: i64 = 64;

fn is_for(parcel: &Parcel, log: &str) -> bool {
    serde_json::from_str::<Value>(&parcel.about).is_ok_and(|a| a["log"] == log)
}

fn device(me: &Me) -> Result<&str, ApiError> {
    me.1.as_deref().filter(|_| me.0.kind == "human").ok_or(forbidden("この端末では使えません"))
}

fn moved() -> ApiError {
    ApiError(StatusCode::CONFLICT, "ほかの端末で変更がありました")
}

async fn end(tx: &mut Conn, log: &str) -> db::Result<i64> {
    db::query_scalar("SELECT COALESCE(MAX(n), 0) FROM history_chunks WHERE log = ?").bind(log).fetch_one(tx).await
}

async fn current(tx: &mut Conn, user: &str) -> db::Result<Option<(String, i64)>> {
    db::query_as("SELECT id, gen FROM history_logs WHERE user_id = ? AND current = 1").bind(user).fetch_optional(tx).await
}

#[derive(Deserialize)]
pub struct To {
    to: String,
}

pub async fn state(Ctx(state): Ctx<State>, me: Me, Query(q): Query<To>) -> Api<Value> {
    device(&me)?;
    let mut tx = state.db.acquire().await?;
    let boxes: Vec<String> = db::query_scalar("SELECT m.mailbox FROM mailboxes m JOIN devices d ON d.key = m.device WHERE d.user_id = ? AND d.active = 1")
        .bind(&me.0.id)
        .fetch_all(&mut *tx)
        .await?;
    let code: Option<String> = db::query_scalar("SELECT box FROM recovery WHERE user_id = ?").bind(&me.0.id).fetch_optional(&mut *tx).await?.flatten();
    let Some((log, gen)) = current(&mut tx, &me.0.id).await? else {
        return Ok(Json(json!({ "log": null, "boxes": boxes, "code": code })));
    };
    let have: Vec<String> = db::query_scalar("SELECT recipient FROM history_parcels WHERE log = ?").bind(&log).fetch_all(&mut *tx).await?;
    let parcel: Option<String> = db::query_scalar("SELECT parcel FROM history_parcels WHERE log = ? AND recipient = ?").bind(&log).bind(&q.to).fetch_optional(&mut *tx).await?;
    Ok(Json(json!({
        "log": log, "gen": gen, "n": end(&mut tx, &log).await?, "boxes": boxes, "code": code,
        "have": have, "parcel": parcel,
    })))
}

#[derive(Deserialize)]
pub struct NewMailbox {
    mailbox: String,
}

pub async fn put_mailbox(Ctx(state): Ctx<State>, me: Me, Json(new): Json<NewMailbox>) -> Api<Value> {
    let device = device(&me)?;
    let wrong = || bad("端末の鍵を確かめられませんでした");
    let mailbox: Mailbox = serde_json::from_str(&new.mailbox).map_err(|_| wrong())?;
    if hex::encode(&mailbox.owner) != device || mailbox.verify(&me.0.id).is_err() {
        return Err(wrong());
    }
    let mut tx = state.write().await?;
    let old: Option<String> = db::query_scalar("SELECT mailbox FROM mailboxes WHERE device = ?").bind(device).fetch_optional(&mut *tx).await?;
    let is_new = old.as_ref() != Some(&new.mailbox);
    if is_new {
        db::query("INSERT INTO mailboxes (device, mailbox) VALUES (?, ?) ON CONFLICT DO UPDATE SET mailbox = excluded.mailbox").bind(device).bind(&new.mailbox).execute(&mut *tx).await?;
    }
    still_active(&mut tx, &me.1).await?;
    tx.commit().await?;
    if is_new {
        // The others can now pass the key on.
        state.hub.send(&me.0.id, Event::Refresh);
    }
    Ok(Json(json!({})))
}

/// The box for a code from before there were any. Later ones come with the package.
#[derive(Deserialize)]
pub struct FirstBox {
    #[serde(rename = "box")]
    code: String,
}

pub async fn put_first_box(Ctx(state): Ctx<State>, me: Me, Json(new): Json<FirstBox>) -> Api<Value> {
    device(&me)?;
    let mut tx = state.write().await?;
    still_active(&mut tx, &me.1).await?;
    let has: Option<String> = db::query_scalar("SELECT box FROM recovery WHERE user_id = ?").bind(&me.0.id).fetch_one(&mut *tx).await?;
    if has.is_none() {
        let list: String = db::query_scalar("SELECT list FROM lists WHERE user_id = ?").bind(&me.0.id).fetch_one(&mut *tx).await?;
        let list = serde_json::from_str(&list).map_err(|_| bad("端末の一覧を確かめられませんでした"))?;
        save_box(&mut tx, &me.0.id, &list, &new.code).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({})))
}

/// Stores where the code can be sent something. The number only grows.
pub async fn save_box(tx: &mut Conn, user: &str, list: &keys::DeviceList, text: &str) -> Result<(), ApiError> {
    let wrong = || bad("復元コードを確かめられませんでした");
    let new: CodeBox = serde_json::from_str(text).map_err(|_| wrong())?;
    new.verify(user, list).map_err(|_| wrong())?;
    let old: Option<String> = db::query_scalar("SELECT box FROM recovery WHERE user_id = ?").bind(user).fetch_one(&mut *tx).await?;
    if old.and_then(|o| serde_json::from_str::<CodeBox>(&o).ok()).is_some_and(|o| o.n >= new.n) {
        return Err(moved());
    }
    db::query("UPDATE recovery SET box = ?, find = ? WHERE user_id = ?").bind(text).bind(&new.find).bind(user).execute(&mut *tx).await?;
    Ok(())
}

#[derive(Deserialize)]
pub struct After {
    after: i64,
}

pub async fn chunks(Ctx(state): Ctx<State>, me: Me, Path(log): Path<String>, Query(q): Query<After>) -> Api<Vec<Value>> {
    device(&me)?;
    let mut tx = state.db.acquire().await?;
    if current(&mut tx, &me.0.id).await?.is_none_or(|c| c.0 != log) {
        return Err(moved());
    }
    let sizes: Vec<(i64, i64)> = db::query_as("SELECT n, length(bytes) FROM history_chunks WHERE log = ? AND n > ? ORDER BY n LIMIT 200").bind(&log).bind(q.after).fetch_all(&mut *tx).await?;
    let mut size = 0;
    let until = sizes.iter().take_while(|(_, s)| { let fits = size == 0 || size + *s as usize <= MOST_AT_ONCE; size += *s as usize; fits }).last().map_or(0, |c| c.0);
    let rows: Vec<(i64, Vec<u8>)> =
        db::query_as("SELECT n, bytes FROM history_chunks WHERE log = ? AND n > ? AND n <= ? ORDER BY n").bind(&log).bind(q.after).bind(until).fetch_all(&mut *tx).await?;
    Ok(Json(rows.into_iter().map(|(n, b)| json!({ "n": n, "bytes": BASE64_STANDARD.encode(b) })).collect()))
}

#[derive(Deserialize)]
pub struct Chunk {
    n: i64,
    bytes: String,
}

/// Only the next number is free. A log that is still being written belongs to one device.
pub async fn add(Ctx(state): Ctx<State>, me: Me, Path(log): Path<String>, Json(new): Json<Chunk>) -> Api<Value> {
    let device = device(&me)?;
    let bytes = BASE64_STANDARD.decode(&new.bytes).map_err(|_| bad("形式が正しくありません"))?;
    let mut tx = state.write().await?;
    still_active(&mut tx, &me.1).await?;
    let known: Option<(bool, String)> = db::query_as("SELECT current, device FROM history_logs WHERE id = ? AND user_id = ?").bind(&log).bind(&me.0.id).fetch_optional(&mut *tx).await?;
    if known.is_none_or(|(current, by)| !current && by != device) {
        return Err(moved());
    }
    let there: Option<Vec<u8>> = db::query_scalar("SELECT bytes FROM history_chunks WHERE log = ? AND n = ?").bind(&log).bind(new.n).fetch_optional(&mut *tx).await?;
    if there.as_ref() == Some(&bytes) {
        return Ok(Json(json!({})));
    }
    if there.is_some() || end(&mut tx, &log).await? + 1 != new.n {
        return Err(moved());
    }
    // Of this log alone. Otherwise a full one could never be replaced by a new one.
    let used: i64 = db::query_scalar("SELECT CAST(COALESCE(SUM(LENGTH(bytes)), 0) AS INTEGER) FROM history_chunks WHERE log = ?").bind(&log).fetch_one(&mut *tx).await?;
    if used + bytes.len() as i64 > MOST_BYTES {
        return Err(ApiError(StatusCode::INSUFFICIENT_STORAGE, "会話の控えがいっぱいです"));
    }
    db::query("INSERT INTO history_chunks (log, n, bytes) VALUES (?, ?, ?)").bind(&log).bind(new.n).bind(&bytes).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({})))
}

/// Begins a log that nobody sees until the switch. An earlier attempt of this device goes.
pub async fn begin(Ctx(state): Ctx<State>, me: Me, Path(log): Path<String>) -> Api<Value> {
    let device = device(&me)?;
    if log.len() != 32 || !log.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad("控えの番号が正しくありません"));
    }
    let mut tx = state.write().await?;
    still_active(&mut tx, &me.1).await?;
    let stale: Vec<String> = db::query_scalar("SELECT id FROM history_logs WHERE user_id = ? AND current = 0 AND (device = ? OR created_at < ? OR device NOT IN (SELECT key FROM devices WHERE active = 1))")
        .bind(&me.0.id)
        .bind(device)
        .bind(now_ms() - 86_400_000)
        .fetch_all(&mut *tx)
        .await?;
    for old in stale {
        drop_log(&mut tx, &old).await?;
    }
    db::query("INSERT INTO history_logs (id, user_id, gen, current, device, created_at) VALUES (?, ?, 0, 0, ?, ?)").bind(&log).bind(&me.0.id).bind(device).bind(now_ms()).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
pub struct Switch {
    /// The log it replaces, and where that ended when it was read.
    from: Option<String>,
    n: i64,
    gen: i64,
    parcels: Vec<String>,
}

/// A device may leave the key only of this log, and for no more than all devices and codes there can
/// be. Counted by device, so that a stolen one cannot use up the room of the others.
async fn keep_parcels(tx: &mut Conn, user: &str, device: &str, log: &str, parcels: &[String]) -> Result<(), ApiError> {
    for text in parcels {
        let wrong = || bad("形式が正しくありません");
        let parcel: Parcel = serde_json::from_str(text).map_err(|_| wrong())?;
        parcel.is_signed(user).map_err(|_| wrong())?;
        let there: i64 = db::query_scalar("SELECT COUNT(*) FROM history_parcels WHERE log = ? AND parcel ->> '$.by' = ?").bind(log).bind(device).fetch_one(&mut *tx).await?;
        if text.len() > MOST_IN_PARCEL || hex::encode(&parcel.by) != device || !is_for(&parcel, log) || there >= MOST_PARCELS {
            return Err(wrong());
        }
        // The first one stays: nobody can take the log away from a device that can read it.
        db::query("INSERT OR IGNORE INTO history_parcels (log, recipient, parcel) VALUES (?, ?, ?)").bind(log).bind(hex::encode(&parcel.to)).bind(text).execute(&mut *tx).await?;
    }
    Ok(())
}

pub async fn switch(Ctx(state): Ctx<State>, me: Me, Path(log): Path<String>, Json(new): Json<Switch>) -> Api<Value> {
    let device = device(&me)?;
    let mut tx = state.write().await?;
    still_active(&mut tx, &me.1).await?;
    let now = current(&mut tx, &me.0.id).await?;
    if now.as_ref().is_some_and(|n| n.0 == log) {
        return Ok(Json(json!({}))); // The answer to this got lost.
    }
    let same = match (&now, &new.from) {
        // One at a time. Otherwise a stolen device could use up all the numbers.
        (None, None) => new.gen == 1,
        (Some((id, gen)), Some(from)) => id == from && gen.checked_add(1) == Some(new.gen) && end(&mut tx, id).await? == new.n,
        _ => false,
    };
    let ours: bool = db::query_scalar("SELECT EXISTS (SELECT 1 FROM history_logs WHERE id = ? AND user_id = ? AND device = ?)").bind(&log).bind(&me.0.id).bind(device).fetch_one(&mut *tx).await?;
    if !same || !ours {
        return Err(moved());
    }
    if let Some((old, _)) = &now {
        drop_log(&mut tx, old).await?;
    }
    db::query("UPDATE history_logs SET current = 1, gen = ? WHERE id = ?").bind(new.gen).bind(&log).execute(&mut *tx).await?;
    // What others are still writing was for the old one.
    let others: Vec<String> = db::query_scalar("SELECT id FROM history_logs WHERE user_id = ? AND current = 0").bind(&me.0.id).fetch_all(&mut *tx).await?;
    for other in others {
        drop_log(&mut tx, &other).await?;
    }
    keep_parcels(&mut tx, &me.0.id, device, &log, &new.parcels).await?;
    tx.commit().await?;
    state.hub.send(&me.0.id, Event::Refresh);
    Ok(Json(json!({})))
}

async fn drop_log(tx: &mut Conn, log: &str) -> db::Result<()> {
    for query in ["DELETE FROM history_chunks WHERE log = ?", "DELETE FROM history_parcels WHERE log = ?", "DELETE FROM history_logs WHERE id = ?"] {
        db::query(query).bind(log).execute(&mut *tx).await?;
    }
    Ok(())
}

/// Everything of a closed account.
pub async fn erase(tx: &mut Conn, user: &str) -> db::Result<()> {
    let logs: Vec<String> = db::query_scalar("SELECT id FROM history_logs WHERE user_id = ?").bind(user).fetch_all(&mut *tx).await?;
    for log in logs {
        drop_log(tx, &log).await?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct Parcels {
    parcels: Vec<String>,
}

pub async fn put_parcels(Ctx(state): Ctx<State>, me: Me, Path(log): Path<String>, Json(new): Json<Parcels>) -> Api<Value> {
    let device = device(&me)?;
    let mut tx = state.write().await?;
    still_active(&mut tx, &me.1).await?;
    if current(&mut tx, &me.0.id).await?.is_none_or(|c| c.0 != log) {
        return Err(moved());
    }
    keep_parcels(&mut tx, &me.0.id, device, &log, &new.parcels).await?;
    tx.commit().await?;
    state.hub.send(&me.0.id, Event::Refresh);
    Ok(Json(json!({})))
}

/// If the log was replaced in the meantime, another device sends the new key.
pub async fn pass_on(tx: &mut Conn, user: &str, device: &str, parcel: &str) -> Result<(), ApiError> {
    match current(&mut *tx, user).await? {
        Some((log, _)) if serde_json::from_str(parcel).is_ok_and(|p| is_for(&p, &log)) => keep_parcels(tx, user, device, &log, &[parcel.to_owned()]).await,
        _ => Ok(()),
    }
}

/// What was sent to the current recovery code, for a device that waits with it.
pub async fn for_code(tx: &mut Conn, user: &str) -> db::Result<Option<String>> {
    let code: Option<String> = db::query_scalar("SELECT box FROM recovery WHERE user_id = ?").bind(user).fetch_optional(&mut *tx).await?.flatten();
    let Some(code) = code.and_then(|c| serde_json::from_str::<CodeBox>(&c).ok()) else { return Ok(None) };
    let Some((log, _)) = current(&mut *tx, user).await? else { return Ok(None) };
    db::query_scalar("SELECT parcel FROM history_parcels WHERE log = ? AND recipient = ?").bind(log).bind(hex::encode(&code.public)).fetch_optional(tx).await
}

#[derive(Deserialize)]
pub struct Finder {
    finder: String,
}

/// Which account a recovery code belongs to. The code has 128 random bits, so nobody can try them out.
pub async fn find(Ctx(state): Ctx<State>, Json(input): Json<Finder>) -> Api<Value> {
    let (id, name, handle, list, sealed) = found(&state, &input.finder).await?;
    Ok(Json(json!({ "account": id, "name": name, "handle": handle, "list": list, "sealed": sealed })))
}

pub async fn found(state: &State, finder: &str) -> Result<(String, String, String, String, String), ApiError> {
    use sha2::{Digest, Sha256};
    db::query_as(
        "SELECT u.id, u.name, u.handle, l.list, r.sealed FROM recovery r JOIN users u ON u.id = r.user_id JOIN lists l ON l.user_id = u.id WHERE r.find = ? AND u.closed_at = 0",
    )
    .bind(hex::encode(&Sha256::digest(finder.as_bytes())))
    .fetch_optional(&state.db)
    .await?
    .ok_or(missing("このコードのアカウントは見つかりません。作り直した新しいコードがないか、確かめてください"))
}
