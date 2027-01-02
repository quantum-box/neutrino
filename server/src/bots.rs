//! Bots: programs that chat with the person who added them, on a device of their own. They make
//! their keys themselves, and their owner reads those from their screen (see `keys::Bot`).

use axum::{Json, extract::State as Ctx};
use keys::hex;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{State, db, accounts::{Me, Session, conflict, denied, issue_token, only_people, read_list, still_active}, api::{Api, bad, check_name, connect, insert_user, introduce, missing}, now_ms, store::User, switches::Part};

const MOST_BOTS: i64 = 50;

#[derive(Deserialize)]
pub struct NewBot {
    name: String,
    /// Of the bot, with its one device.
    list: String,
    greeting: String,
}

/// Lets in the bot whose code this person has read. Safe to repeat.
pub async fn create(Ctx(state): Ctx<State>, Me(me, device): Me, Json(input): Json<NewBot>) -> Api<Value> {
    only_people(&me)?;
    state.switches.check(Part::Bots).await?;
    let name = check_name(&input.name)?.to_owned();
    let failed = || bad("このボットを確かめられませんでした");
    let account = serde_json::from_str::<keys::DeviceList>(&input.list).map(|l| l.account).unwrap_or_default();
    // Such a number follows from the key, so it cannot be somebody else's.
    if !keys::is_bot(&account) {
        return Err(failed());
    }
    let list = read_list(&input.list, &account)?;
    let [entry] = &list.entries[..] else { return Err(failed()) };
    if hex::decode(&input.greeting).is_none_or(|g| g.len() > 1000) {
        return Err(failed());
    }
    let text = serde_json::to_string(&list).map_err(|_| failed())?;
    let bot = User { id: account, handle: format!("bot_{}", &Uuid::new_v4().simple().to_string()[..12]), name, kind: "bot".into(), owner_id: Some(me.id.clone()) };
    let mut tx = state.write().await?;
    // The answer to the first time may have got lost.
    let known: Option<(String, Option<String>, i64)> = db::query_as("SELECT kind, owner_id, closed_at FROM users WHERE id = ?").bind(&bot.id).fetch_optional(&mut *tx).await?;
    if let Some((kind, owner, closed)) = known {
        let kept: Option<String> = db::query_scalar("SELECT list FROM lists WHERE user_id = ?").bind(&bot.id).fetch_optional(&mut *tx).await?;
        let same = kind == "bot" && owner.as_ref() == Some(&me.id) && closed == 0 && kept.as_ref() == Some(&text);
        return if same { Ok(Json(json!({ "id": bot.id }))) } else { Err(conflict("このボットは、すでに使われています。ボットの保存先を空にして、もう一度始めてください")) };
    }
    insert_user(&mut tx, &bot).await?;
    still_active(&mut tx, &device).await?;
    let many: i64 = db::query_scalar("SELECT COUNT(*) FROM users WHERE owner_id = ? AND kind = 'bot' AND closed_at = 0").bind(&me.id).fetch_one(&mut *tx).await?;
    if many > MOST_BOTS {
        return Err(bad("ボットは50個までです。使わないボットを削除してください"));
    }
    let added = db::query("INSERT OR IGNORE INTO devices (key, user_id, name, login_kind, login_subject, active, added_at, seen_at) VALUES (?, ?, 'ボット', 'bot', '', 1, ?, 0)")
        .bind(hex::encode(&entry.device))
        .bind(&bot.id)
        .bind(now_ms())
        .execute(&mut *tx)
        .await?;
    if added.rows_affected() == 0 {
        return Err(failed());
    }
    db::query("INSERT INTO lists (user_id, list) VALUES (?, ?)").bind(&bot.id).bind(&text).execute(&mut *tx).await?;
    crate::ledger::enter(&mut tx, &list).await?;
    db::query("INSERT INTO bots (user_id, greeting) VALUES (?, ?)").bind(&bot.id).bind(&input.greeting).execute(&mut *tx).await?;
    connect(&mut tx, &me.id, &bot.id).await?;
    tx.commit().await?;
    introduce(&state, &me.id, &bot.id);
    Ok(Json(json!({ "id": bot.id })))
}

#[derive(Deserialize)]
pub struct Signin {
    device: String,
    nonce: String,
    /// By the device, over the number it was given.
    signature: String,
}

/// 404 as long as nobody has added the bot, and again once it was deleted.
pub async fn signin(Ctx(state): Ctx<State>, Json(input): Json<Signin>) -> Api<Value> {
    let device = hex::decode(&input.device).ok_or_else(denied)?;
    keys::verify_sign_in(&device, &format!("bot:{}", input.nonce), &hex::decode(&input.signature).unwrap_or_default()).map_err(|_| denied())?;
    let device = hex::encode(&device);
    let mut tx = state.write().await?;
    let fresh = db::query("DELETE FROM nonces WHERE hash = ? AND expires_at > ?").bind(&input.nonce).bind(now_ms()).execute(&mut *tx).await?;
    if fresh.rows_affected() == 0 {
        return Err(denied());
    }
    let bot: Option<User> = db::query_as(
        "SELECT u.id, u.handle, u.name, u.kind, u.owner_id FROM users u JOIN devices d ON d.user_id = u.id WHERE d.key = ? AND d.active = 1 AND u.kind = 'bot' AND u.closed_at = 0",
    )
    .bind(&device)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(bot) = bot else {
        tx.commit().await?;
        return Err(missing("このボットは、まだ追加されていないか、削除されました"));
    };
    let greeting: String = db::query_scalar("SELECT greeting FROM bots WHERE user_id = ?").bind(&bot.id).fetch_one(&mut *tx).await?;
    let token = issue_token(&mut tx, &bot.id, Some(&device)).await?;
    tx.commit().await?;
    // The one before has lost its session.
    state.hub.hang_up_all(&bot.id);
    let session = Session { token, user: bot, active: true };
    Ok(Json(json!({ "session": session, "greeting": greeting })))
}
