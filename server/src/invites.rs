//! Invite links. The same link is behind the QR code a person shows.

use axum::{
    extract::{Path, State as Ctx},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
    Json,
};
use rand::{rngs::OsRng, RngCore};
use serde::Serialize;
use serde_json::{json, Value};

use crate::{
    accounts::Human,
    api::{ask, bad, connect, found, introduce, missing, settle, Api, ApiError, Found},
    hub::Event,
    db, now_ms,
    store::User,
    State,
};

const DAY: i64 = 24 * 3600 * 1000;
const JAPAN: i64 = 9 * 3600 * 1000;
/// A link handed out now should still work for a few days.
const LEAST_LEFT: i64 = 3 * DAY;

#[derive(Serialize)]
pub struct Invite {
    url: String,
    expires_at: i64,
}

/// The end of the seventh day from now in Japan, so "until that day" holds all day long.
fn expiry(now: i64) -> i64 {
    ((now + JAPAN) / DAY + 8) * DAY - JAPAN - 1
}

async fn current(state: &State, me: &User) -> Result<Invite, ApiError> {
    let now = now_ms();
    db::query("DELETE FROM invites WHERE expires_at <= ?").bind(now).execute(&state.db).await?;
    let known: Option<(String, i64)> = db::query_as(
        "SELECT code, expires_at FROM invites WHERE user_id = ? AND expires_at > ? ORDER BY expires_at DESC LIMIT 1",
    )
    .bind(&me.id)
    .bind(now + LEAST_LEFT)
    .fetch_optional(&state.db)
    .await?;
    let (code, expires_at) = match known {
        Some(known) => known,
        None => {
            let mut bytes = [0u8; 12];
            OsRng.fill_bytes(&mut bytes);
            let code: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            db::query("INSERT INTO invites (code, user_id, expires_at) VALUES (?, ?, ?)")
                .bind(&code)
                .bind(&me.id)
                .bind(expiry(now))
                .execute(&state.db)
                .await?;
            (code, expiry(now))
        }
    };
    Ok(Invite { url: format!("{}/i/{code}", state.public_url), expires_at })
}

pub async fn mine(Ctx(state): Ctx<State>, Human(me): Human) -> Api<Invite> {
    Ok(Json(current(&state, &me).await?))
}

/// Stops every link given out so far and makes a new one.
pub async fn renew(Ctx(state): Ctx<State>, Human(me): Human) -> Api<Invite> {
    db::query("DELETE FROM invites WHERE user_id = ?").bind(&me.id).execute(&state.db).await?;
    Ok(Json(current(&state, &me).await?))
}

async fn inviter(state: &State, code: &str) -> db::Result<Option<User>> {
    db::query_as(
        "SELECT u.id, u.handle, u.name, u.kind, u.owner_id FROM users u
         JOIN invites i ON i.user_id = u.id WHERE i.code = ? AND i.expires_at > ?",
    )
    .bind(code)
    .bind(now_ms())
    .fetch_optional(&state.db)
    .await
}

fn gone() -> ApiError {
    missing("この招待は使えなくなっています。新しいものを送ってもらってください")
}

pub async fn show(Ctx(state): Ctx<State>, Human(me): Human, Path(code): Path<String>) -> Api<Found> {
    let user = inviter(&state, &code).await?.ok_or_else(gone)?;
    Ok(Json(found(&state, &me, user).await?))
}

pub async fn accept(Ctx(state): Ctx<State>, Human(me): Human, Path(code): Path<String>) -> Api<Value> {
    let user = inviter(&state, &code).await?.ok_or_else(gone)?;
    if user.id == me.id {
        return Err(bad("これはあなたの招待です"));
    }
    let accepted = || Ok(Json(json!({ "status": "accepted" })));
    // One transaction, so that being removed at this very moment is not undone.
    let mut tx = state.write().await?;
    crate::operators::may_reach_others(&mut tx, &me.id).await?;
    // A request already waiting from them settles it, even after a removal.
    if !settle(&mut tx, &me.id, &user.id).await? {
        let (friends, turned_away): (bool, bool) = db::query_as(
            "SELECT EXISTS (SELECT 1 FROM friends WHERE user_id = ? AND friend_id = ? AND status = 'accepted'),
                    EXISTS (SELECT 1 FROM removals WHERE user_id = ? AND friend_id = ?)",
        )
        .bind(&me.id)
        .bind(&user.id)
        .bind(&user.id)
        .bind(&me.id)
        .fetch_one(&mut *tx)
        .await?;
        if friends {
            return accepted();
        }
        if turned_away {
            tx.commit().await?;
            ask(&state, &me.id, &user.id).await?;
            return Ok(Json(json!({ "status": "pending" })));
        }
        connect(&mut tx, &me.id, &user.id).await?;
        db::query("INSERT OR IGNORE INTO joined (user_id, friend_id) VALUES (?, ?)")
            .bind(&user.id)
            .bind(&me.id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    introduce(&state, &me.id, &user.id);
    accepted()
}

/// I have seen that this person came in through my invite.
pub async fn seen(Ctx(state): Ctx<State>, Human(me): Human, Path(id): Path<String>) -> Api<Value> {
    db::query("DELETE FROM joined WHERE user_id = ? AND friend_id = ?").bind(&me.id).bind(&id).execute(&state.db).await?;
    state.hub.send(&me.id, Event::Refresh);
    Ok(Json(json!({})))
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// What a browser or a phone's camera app opens. It leads into the app.
pub async fn page(Ctx(state): Ctx<State>, Path(code): Path<String>) -> Result<Response, ApiError> {
    let (status, title, body) = match inviter(&state, &code).await? {
        Some(user) => (
            StatusCode::OK,
            format!("{}さんからの招待", escape(&user.name)),
            format!(
                "<p>「{app}」は、家族や友だちと話すアプリです。友だちになって、トークを始められます。</p><a href=\"musubi://i/{code}\">{app}で開く</a>\
                 <small>「{app}」をまだ入れていない場合は、入れたあとにこのページをもう一度開いてください。</small>",
                code = escape(&code),
                app = escape(&state.app_name)
            ),
        ),
        None => (
            StatusCode::NOT_FOUND,
            "この招待は使えません".into(),
            "<p>期限が切れたか、取り消されています。新しいものを送ってもらってください。</p>".into(),
        ),
    };
    let html = format!(
        "<!DOCTYPE html><html lang=\"ja\"><head><meta charset=\"utf-8\"><title>{title}</title>\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex\">\
         <meta property=\"og:title\" content=\"{title}\"><style>\
         :root{{color-scheme:light dark}}body{{margin:0;min-height:100dvh;display:grid;place-content:center;justify-items:center;\
         gap:20px;padding:24px;box-sizing:border-box;text-align:center;font:17px/1.7 system-ui,sans-serif}}\
         h1{{font-size:26px;line-height:1.4;margin:0;overflow-wrap:anywhere}}p{{margin:0;max-width:24em}}\
         a{{background:#1769e0;color:#fff;text-decoration:none;font-weight:600;padding:13px 36px;border-radius:14px}}\
         small{{max-width:26em;font-size:14px;opacity:.75}}</style></head><body><h1>{title}</h1>{body}</body></html>"
    );
    let headers = [
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'"),
    ];
    Ok((status, headers, Html(html)).into_response())
}
