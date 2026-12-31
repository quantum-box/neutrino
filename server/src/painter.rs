//! Stickers that people have drawn for them. The device sends a wish in words, and maybe a sticker of
//! its owner's or a photo to go by, and gets one picture back. Neither is stored or logged here. Of several at once,
//! which takes minutes, it can ask and then close: they lie here, sealed, until it fetches them. The painter is
//! OpenAI, asked through Tachyon's model gateway, and neither is told who asks. The words on a sticker are put there by the device.
use std::{collections::HashSet, sync::Mutex, time::Duration};

use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit};
use axum::{extract::{Path, State as Ctx}, http::{header, StatusCode}, response::{IntoResponse, Response}, Json};
use base64::{prelude::BASE64_STANDARD, Engine};
use keys::hex;
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    accounts::{still_active, Me},
    api::{bad, forbidden, missing, Api, ApiError},
    clock, db, files, now_ms, push, State,
};

/// Unless `STICKERS_MODEL` says otherwise.
const MODEL: &str = "gpt-image-2.5-flare";
/// Of one person. Each picture costs money.
const PER_DAY: i64 = 20;
/// Of everybody together, unless `STICKERS_PER_DAY` says otherwise.
const ALL_PER_DAY: i64 = 300;
const MOST_WISH: usize = 300;
/// Of the picture to go by. In base64 it fits into what a request may have.
const MOST_MODEL: usize = 700 << 10;
const MOST_PICTURE: usize = 8 << 20;
/// The device waits for 60 seconds, as in assist.rs.
const LONGEST: Duration = Duration::from_secs(55);
/// While nobody waits for it.
const LONGEST_ASIDE: Duration = Duration::from_secs(150);
const MOST_IN_SET: usize = 8;
const AT_ONCE: usize = 4;
const TRIES: i64 = 3;
/// Then what nobody has fetched goes.
const KEPT: i64 = 7 * 24 * 3600 * 1000;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG: &[u8] = b"\xff\xd8\xff";

/// Whoever draws. Only there once somebody has set it up.
pub struct Painter {
    way: Option<Way>,
    all_per_day: i64,
    /// Who draws for sets, and what they are at.
    hands: tokio::sync::Semaphore,
    taken: Mutex<HashSet<(String, i64)>>,
}

struct Way {
    http: reqwest::Client,
    host: String,
    key: String,
    /// Whose money it is.
    tenant: String,
    model: String,
}

enum Failure {
    /// The painter does not draw such a thing.
    Refused,
    /// For the log: only the kind of trouble, never what was asked.
    Broken(String),
}

impl Painter {
    /// `set`: the settings by name.
    pub fn new(set: impl Fn(&str) -> Option<String>) -> Self {
        let way = set("TACHYON_API_KEY").zip(set("TACHYON_TENANT_ID")).map(|(key, tenant)| Way {
            http: reqwest::Client::new(),
            host: set("TACHYON_HOST").unwrap_or_else(|| "https://api.n1.tachy.one".into()).trim_end_matches('/').into(),
            key,
            tenant,
            model: set("STICKERS_MODEL").unwrap_or_else(|| MODEL.into()),
        });
        Self { way, all_per_day: set("STICKERS_PER_DAY").and_then(|n| n.parse().ok()).unwrap_or(ALL_PER_DAY), hands: tokio::sync::Semaphore::new(AT_ONCE), taken: Mutex::default() }
    }
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    Simple,
    Anime,
    Watercolor,
    Pixel,
    Plush,
}

impl Style {
    fn words(self) -> &'static str {
        match self {
            Self::Simple => "loose, charming hand-drawn doodle with a few thick lines and flat colours",
            Self::Anime => "Japanese anime, clean line art with cel shading",
            Self::Watercolor => "soft watercolour with gentle outlines",
            Self::Pixel => "pixel art with large, clearly visible pixels",
            Self::Plush => "photo-like felt plush toy",
        }
    }
}

#[derive(Deserialize)]
pub struct Wish {
    wish: String,
    /// Up to the painter if there is none.
    #[serde(default)]
    style: Option<Style>,
    /// A picture to go by, in base64. A PNG is a sticker: the same character again, or this one with a change. A JPEG is a photo.
    #[serde(default)]
    from: Option<String>,
}

fn prompt(wish: &str, style: Option<Style>, from: Option<&[u8]>) -> String {
    let mut text = String::from(
        "Draw one sticker for a chat between family and friends. One character or thing, centred, whole, filling the picture, \
         with a clear pose and expression that can still be read when it is tiny. Transparent background: no scenery, no frame, no shadow on the ground. \
         No letters, words, numbers or speech bubbles anywhere: the app adds words itself.",
    );
    let photo = from.is_some_and(|p| p.starts_with(JPEG));
    if photo {
        text += "\nThe picture given is a photo. Draw its main subject anew as a cute, simplified cartoon character, recognisable by hair, clothes, colours or markings. \
                 It must look drawn, never like a retouched photo. Leave out the background and everybody else, unless the wish says otherwise.";
    } else if from.is_some() {
        text += "\nThe picture given is an earlier sticker. Keep its character and its style of drawing exactly recognisable, and change only what the wish asks for. Leave out any words that are on it.";
    }
    if let Some(style) = style.filter(|_| photo || from.is_none()) {
        text += &format!("\nStyle: {}.", style.words());
    }
    // As JSON, so that it is clear where the wish ends.
    text + &format!("\nWhat the person wishes for, usually in Japanese: {}", json!(wish))
}

impl Way {
    async fn draw(&self, prompt: &str, from: Option<&[u8]>) -> Result<Vec<u8>, Failure> {
        let broken = |what: &str| Failure::Broken(what.into());
        let mut look = json!({ "model": self.model, "prompt": prompt, "size": "1024x1024", "quality": "medium", "background": "transparent", "output_format": "png", "n": 1 });
        if let Some(picture) = from {
            look["reference_images"] = json!([BASE64_STANDARD.encode(picture)]);
        }
        let ask = self.http.post(format!("{}/v1/ai/images/generations", self.host)).bearer_auth(&self.key).header("x-operator-id", &self.tenant).json(&look);
        let answer = ask.send().await.map_err(|_| broken("cannot be reached"))?;
        let status = answer.status().as_u16();
        let said = answer.text().await.map_err(|_| Failure::Broken(format!("cut off, {status}")))?;
        if status != 200 {
            // The gateway passes on only what OpenAI says, not its code for it.
            let refused = ["safety system", "moderation_blocked", "content_policy_violation"].iter().any(|sign| said.contains(sign));
            return Err(if refused { Failure::Refused } else { Failure::Broken(format!("{status}")) });
        }
        let said: Value = serde_json::from_str(&said).map_err(|_| broken("no JSON"))?;
        let png = said["data"][0]["b64_json"].as_str().and_then(|b| BASE64_STANDARD.decode(b).ok()).filter(|p| p.starts_with(PNG) && p.len() <= MOST_PICTURE).ok_or_else(|| broken("no picture"))?;
        // What it costs decides what people pay. Not a word on who or what.
        tracing::info!(nanodollars = said["cost_nanodollars"].as_i64(), "a sticker");
        Ok(png)
    }
}

fn today() -> i64 {
    now_ms() / 86_400_000
}

async fn left(state: &State, user: &str) -> db::Result<i64> {
    let mut db = state.db.acquire().await?;
    let mine: Option<i64> = db::query_scalar("SELECT n FROM painted WHERE user_id = ? AND day = ?").bind(user).bind(today()).fetch_optional(&mut *db).await?;
    let all: i64 = db::query_scalar("SELECT COALESCE(SUM(n), 0) FROM painted WHERE day = ?").bind(today()).fetch_one(&mut *db).await?;
    Ok((PER_DAY - mine.unwrap_or(0)).min(state.painter.all_per_day - all).max(0))
}

/// Before anything is drawn, so that several at once cannot get past the limit.
async fn count(state: &State, tx: &mut db::Tx, user: &str, day: i64, more: i64) -> Result<(), ApiError> {
    let full = |text| Err(ApiError(StatusCode::TOO_MANY_REQUESTS, text));
    db::query("DELETE FROM painted WHERE day < ?").bind(day).execute(&mut **tx).await?;
    let mine: Option<i64> = db::query_scalar("SELECT n FROM painted WHERE user_id = ? AND day = ?").bind(user).bind(day).fetch_optional(&mut **tx).await?;
    let all: i64 = db::query_scalar("SELECT COALESCE(SUM(n), 0) FROM painted WHERE day = ?").bind(day).fetch_one(&mut **tx).await?;
    if mine.unwrap_or(0) + more > PER_DAY {
        return full(if more > 1 { "今日作れる枚数が足りません。明日の朝9時を過ぎてから、またお試しください" } else { "今日作れる枚数を使い切りました。明日の朝9時を過ぎてから、またお試しください" });
    }
    if all + more > state.painter.all_per_day {
        return full("今日は混み合っていて、もう作れません。明日の朝9時を過ぎてから、またお試しください");
    }
    db::query("INSERT OR REPLACE INTO painted (user_id, day, n) VALUES (?, ?, ?)").bind(user).bind(day).bind(mine.unwrap_or(0) + more).execute(&mut **tx).await?;
    Ok(())
}

fn may_ask(me: &Me) -> Result<(), ApiError> {
    if me.0.kind != "human" || me.1.is_none() { Err(forbidden("この端末では使えません")) } else { Ok(()) }
}

/// Whether stickers can be made here, and how many more this person may have today.
pub async fn about(Ctx(state): Ctx<State>, me: Me) -> Api<Value> {
    may_ask(&me)?;
    Ok(Json(json!({ "on": state.painter.way.is_some(), "left": left(&state, &me.0.id).await? })))
}

const OFF: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "スタンプを作る AI がまだ接続されていません");

fn check(wish: &str) -> Result<(), ApiError> {
    if wish.is_empty() || wish.chars().count() > MOST_WISH { Err(bad("どんな絵にするかを、300文字までで書いてください")) } else { Ok(()) }
}

fn model(text: &str) -> Result<Vec<u8>, ApiError> {
    BASE64_STANDARD.decode(text).ok().filter(|p| (p.starts_with(PNG) || p.starts_with(JPEG)) && p.len() <= MOST_MODEL).ok_or(bad("もとにする絵を読み取れません"))
}

pub async fn draw(Ctx(state): Ctx<State>, me: Me, Json(asked): Json<Wish>) -> Result<Response, ApiError> {
    may_ask(&me)?;
    let wish = asked.wish.trim();
    check(wish)?;
    let from = match &asked.from {
        None => None,
        Some(text) => Some(model(text)?),
    };
    let way = state.painter.way.as_ref().ok_or(OFF)?;
    let day = today();
    let mut tx = state.write().await?;
    count(&state, &mut tx, &me.0.id, day, 1).await?;
    tx.commit().await?;
    let prompt = prompt(wish, asked.style, from.as_deref());
    let done = clock::here(clock::within(LONGEST, way.draw(&prompt, from.as_deref()))).await.unwrap_or_else(|| Err(Failure::Broken("too slow".into())));
    match done {
        Ok(png) => Ok(([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "no-store")], png).into_response()),
        // This one counts, so that nobody tries for hours.
        Err(Failure::Refused) => Err(ApiError(StatusCode::UNPROCESSABLE_ENTITY, "この内容の絵は作れません。言葉を変えてお試しください")),
        Err(Failure::Broken(why)) => {
            tracing::error!(%why, "no sticker");
            db::query("UPDATE painted SET n = n - 1 WHERE user_id = ? AND day = ? AND n > 0").bind(&me.0.id).bind(day).execute(&state.db).await?;
            Err(ApiError(StatusCode::BAD_GATEWAY, "うまく作れませんでした。少し待ってから、もう一度お試しください"))
        }
    }
}

// ---- several at once, while the app may be closed ----

/// All of one character.
#[derive(Deserialize)]
pub struct Order {
    /// Chosen at random by the device, so that asking again does no harm.
    id: String,
    /// Made by the device for this alone, to seal all of it with.
    key: String,
    from: String,
    wishes: Vec<String>,
}

/// What is kept of an order until all is drawn.
#[derive(Serialize, Deserialize)]
struct Asked {
    from: String,
    wishes: Vec<String>,
}

fn cipher(key: &str) -> Option<Aes256Gcm> {
    Aes256Gcm::new_from_slice(&hex::decode(key)?).ok()
}

fn seal(key: &str, plain: &[u8]) -> Option<Vec<u8>> {
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    Some([&nonce[..], &cipher(key)?.encrypt(&nonce.into(), plain).ok()?].concat())
}

fn open(key: &str, sealed: &[u8]) -> Option<Vec<u8>> {
    let (nonce, sealed) = sealed.split_first_chunk::<12>()?;
    cipher(key)?.decrypt(&(*nonce).into(), sealed).ok()
}

/// Where the order lies, and each picture. No photo can have such a name.
fn asked_at(set: &str) -> String {
    format!("set-{set}")
}
fn made_at(set: &str, n: i64) -> String {
    format!("set-{set}-{n}")
}

fn unkept(error: std::io::Error) -> ApiError {
    tracing::error!(%error, "files for stickers");
    ApiError(StatusCode::INTERNAL_SERVER_ERROR, "サーバーで問題が起きました")
}

/// Only for the device that asked: no other has the key.
async fn my_set(state: &State, me: &Me, id: &str) -> Result<(), ApiError> {
    let mine: bool = db::query_scalar("SELECT EXISTS (SELECT 1 FROM sets WHERE id = ? AND user_id = ? AND device = ?)").bind(id).bind(&me.0.id).bind(&me.1).fetch_one(&state.db).await?;
    if mine { Ok(()) } else { Err(missing("このスタンプは、もうサーバーにありません")) }
}

/// Safe to repeat.
pub async fn order(Ctx(state): Ctx<State>, me: Me, Json(new): Json<Order>) -> Api<Value> {
    may_ask(&me)?;
    if !files::is_name(&new.id) || hex::decode(&new.key).is_none_or(|k| k.len() != 32) || new.wishes.is_empty() || new.wishes.len() > MOST_IN_SET {
        return Err(bad("スタンプの頼み方が正しくありません"));
    }
    new.wishes.iter().try_for_each(|wish| check(wish.trim()))?;
    model(&new.from)?;
    if state.painter.way.is_none() || matches!(state.files, files::Files::Off) {
        return Err(OFF);
    }
    if db::query_scalar::<bool>("SELECT EXISTS (SELECT 1 FROM sets WHERE id = ?)").bind(&new.id).fetch_one(&state.db).await? {
        return my_set(&state, &me, &new.id).await.map(|()| Json(json!({})));
    }
    let Some(asked) = seal(&new.key, json!(Asked { from: new.from, wishes: new.wishes.clone() }).to_string().as_bytes()) else { return Err(bad("スタンプの頼み方が正しくありません")) };
    // Before anybody can begin with it.
    state.files.put(&asked_at(&new.id), asked.into()).await.map_err(unkept)?;
    let done = async {
        let mut tx = state.write().await?;
        still_active(&mut tx, &me.1).await?;
        count(&state, &mut tx, &me.0.id, today(), new.wishes.len() as i64).await?;
        db::query("INSERT INTO sets (id, user_id, device, key, day, at) VALUES (?, ?, ?, ?, ?, ?)").bind(&new.id).bind(&me.0.id).bind(&me.1).bind(&new.key).bind(today()).bind(now_ms()).execute(&mut *tx).await?;
        for n in 0..new.wishes.len() as i64 {
            db::query("INSERT INTO set_pieces (set_id, n, state) VALUES (?, ?, 'waiting')").bind(&new.id).bind(n).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok::<_, ApiError>(())
    };
    if let Err(error) = done.await {
        // The same order may have come twice at once, and the other one needs it.
        if my_set(&state, &me, &new.id).await.is_err() {
            state.files.remove(&asked_at(&new.id)).await.map_err(unkept)?;
            return Err(error);
        }
    }
    start(&state).await;
    Ok(Json(json!({})))
}

/// How far it is, and whether the device will be rung. One that is `done` can be fetched, also while others are still drawn.
pub async fn progress(Ctx(state): Ctx<State>, me: Me, Path(id): Path<String>) -> Api<Value> {
    my_set(&state, &me, &id).await?;
    let pieces: Vec<String> = db::query_scalar("SELECT state FROM set_pieces WHERE set_id = ? ORDER BY n").bind(&id).fetch_all(&state.db).await?;
    Ok(Json(json!({ "pieces": pieces, "rings": push::reaches(&state, &me.1).await? })))
}

pub async fn fetch(Ctx(state): Ctx<State>, me: Me, Path((id, n)): Path<(String, i64)>) -> Result<Response, ApiError> {
    my_set(&state, &me, &id).await?;
    let sealed = state.files.get(&made_at(&id, n)).await.map_err(unkept)?.ok_or(missing("このスタンプは、まだできていません"))?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "private, no-store")], sealed).into_response())
}

/// The device has all it wants of it. Safe to repeat.
pub async fn clear(Ctx(state): Ctx<State>, me: Me, Path(id): Path<String>) -> Api<Value> {
    if my_set(&state, &me, &id).await.is_ok() {
        drop_set(&state, &id).await?;
    }
    Ok(Json(json!({})))
}

async fn drop_set(state: &State, id: &str) -> Result<(), ApiError> {
    let sweep = || async {
        state.files.remove(&asked_at(id)).await?;
        for n in 0..MOST_IN_SET as i64 {
            state.files.remove(&made_at(id, n)).await?;
        }
        Ok(())
    };
    // First these, so that none is left that nobody knows of. And again, as one may have been finished meanwhile.
    sweep().await.map_err(unkept)?;
    let mut tx = state.write().await?;
    // What nobody has begun with costs nothing.
    db::query("UPDATE painted SET n = MAX(0, n - (SELECT COUNT(*) FROM set_pieces WHERE set_id = ? AND state = 'waiting' AND tries = 0)) WHERE (user_id, day) IN (SELECT user_id, day FROM sets WHERE id = ?)")
        .bind(id).bind(id).execute(&mut *tx).await?;
    db::query("DELETE FROM set_pieces WHERE set_id = ?").bind(id).execute(&mut *tx).await?;
    db::query("DELETE FROM sets WHERE id = ?").bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    sweep().await.map_err(unkept)
}

/// Those that nobody has fetched for long, or whose device or person is gone.
pub async fn tidy(state: &State) {
    let old: db::Result<Vec<String>> = db::query_scalar("SELECT id FROM sets WHERE at <= ? OR NOT EXISTS (SELECT 1 FROM devices d JOIN users u ON u.id = d.user_id WHERE d.key = device AND d.active = 1 AND u.id = sets.user_id AND u.closed_at = 0)")
        .bind(now_ms() - KEPT).fetch_all(&state.db).await;
    match old {
        Ok(old) => for id in old {
            if let Err(ApiError(status, _)) = drop_set(state, &id).await {
                tracing::error!(%status, "old stickers");
            }
        },
        Err(error) => tracing::error!(%error, "old stickers"),
    }
}

pub async fn is_waiting(state: &State) -> bool {
    db::query_scalar("SELECT EXISTS (SELECT 1 FROM set_pieces WHERE state = 'waiting')").fetch_one(&state.db).await.unwrap_or(false)
}

/// Has what is waiting drawn, on the side.
#[cfg(not(target_arch = "wasm32"))]
pub async fn start(state: &State) {
    if is_waiting(state).await {
        let own = state.clone();
        state.tasks.spawn(async move { work(&own, Duration::MAX).await });
    }
}

/// There, what goes on after an answer may be cut off, so an alarm does it.
#[cfg(target_arch = "wasm32")]
pub async fn start(_: &State) {
    clock::here(crate::worker::wake()).await;
}

/// Until nothing is waiting. Begins no other after `most`.
pub async fn work(state: &State, most: Duration) {
    let until = now_ms().saturating_add(most.as_millis().try_into().unwrap_or(i64::MAX));
    let hand = || async {
        let Ok(_hand) = state.painter.hands.try_acquire() else { return };
        while now_ms() < until {
            let Some(piece) = next(state).await else { return };
            if let Err(error) = paint(state, &piece.0, piece.1).await {
                tracing::error!(%error, "drawing a set");
                // Not at once again, whatever it is.
                clock::sleep(Duration::from_secs(2)).await;
            }
            state.painter.taken.lock().unwrap().remove(&piece);
        }
    };
    tokio::join!(hand(), hand(), hand(), hand());
}

async fn next(state: &State) -> Option<(String, i64)> {
    let waiting: db::Result<Vec<(String, i64)>> = db::query_as("SELECT p.set_id, p.n FROM set_pieces p JOIN sets s ON s.id = p.set_id WHERE p.state = 'waiting' ORDER BY s.at, p.n LIMIT 100").fetch_all(&state.db).await;
    let waiting = waiting.map_err(|error| tracing::error!(%error, "drawing a set")).ok()?;
    let mut taken = state.painter.taken.lock().unwrap();
    let free = waiting.into_iter().find(|piece| !taken.contains(piece))?;
    taken.insert(free.clone());
    Some(free)
}

async fn paint(state: &State, set: &str, n: i64) -> db::Result<()> {
    let of: Option<(String, i64)> = db::query_as("SELECT s.key, p.tries FROM set_pieces p JOIN sets s ON s.id = p.set_id WHERE p.set_id = ? AND p.n = ? AND p.state = 'waiting'").bind(set).bind(n).fetch_optional(&state.db).await?;
    let Some((key, tries)) = of else { return Ok(()) };
    // Also counts those in which the server stopped.
    if tries >= TRIES {
        return finish(state, set, n, "failed").await;
    }
    db::query("UPDATE set_pieces SET tries = tries + 1 WHERE set_id = ? AND n = ?").bind(set).bind(n).execute(&state.db).await?;
    let outcome = async {
        let broken = |what: &str| Failure::Broken(what.into());
        let way = state.painter.way.as_ref().ok_or_else(|| broken("no key"))?;
        let sealed = state.files.get(&asked_at(set)).await.ok().flatten().ok_or_else(|| broken("the order is gone"))?;
        let asked: Asked = open(&key, &sealed).and_then(|o| serde_json::from_slice(&o).ok()).ok_or_else(|| broken("the order cannot be read"))?;
        let (wish, from) = asked.wishes.get(n as usize).zip(BASE64_STANDARD.decode(&asked.from).ok()).ok_or_else(|| broken("the order is wrong"))?;
        let prompt = prompt(wish.trim(), None, Some(&from));
        let png = clock::here(clock::within(LONGEST_ASIDE, way.draw(&prompt, Some(&from)))).await.unwrap_or_else(|| Err(broken("too slow")))?;
        let sealed = seal(&key, &png).ok_or_else(|| broken("sealing"))?;
        state.files.put(&made_at(set, n), sealed.into()).await.map_err(|_| broken("keeping it"))
    };
    match outcome.await {
        Ok(()) => finish(state, set, n, "done").await,
        // This one counts, as in `draw`.
        Err(Failure::Refused) => finish(state, set, n, "refused").await,
        Err(Failure::Broken(why)) => {
            tracing::error!(%why, "no sticker for a set");
            if tries + 1 >= TRIES {
                return finish(state, set, n, "failed").await;
            }
            clock::sleep(Duration::from_secs(2)).await;
            Ok(())
        }
    }
}

async fn finish(state: &State, set: &str, n: i64, how: &str) -> db::Result<()> {
    let mut tx = state.write().await?;
    let still = db::query("UPDATE set_pieces SET state = ? WHERE set_id = ? AND n = ? AND state = 'waiting'").bind(how).bind(set).bind(n).execute(&mut *tx).await?;
    if still.rows_affected() == 0 {
        drop(tx);
        // Nobody wants it any more.
        return state.files.remove(&made_at(set, n)).await.map_err(|e| db::Error::Database(e.to_string()));
    }
    if how == "failed" {
        db::query("UPDATE painted SET n = n - 1 WHERE n > 0 AND (user_id, day) IN (SELECT user_id, day FROM sets WHERE id = ?)").bind(set).execute(&mut *tx).await?;
    }
    let (left, made): (i64, i64) = db::query_as("SELECT COALESCE(SUM(state = 'waiting'), 0), COALESCE(SUM(state = 'done'), 0) FROM set_pieces WHERE set_id = ?").bind(set).fetch_one(&mut *tx).await?;
    let device: String = db::query_scalar("SELECT device FROM sets WHERE id = ?").bind(set).fetch_one(&mut *tx).await?;
    if left == 0 {
        // From now on only the device can open them.
        db::query("UPDATE sets SET key = '' WHERE id = ?").bind(set).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    if left == 0 {
        push::stickers(state, &device, set, made);
        if let Err(error) = state.files.remove(&asked_at(set)).await {
            tracing::error!(%error, "an order that is done");
        }
    }
    Ok(())
}
