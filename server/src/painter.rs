//! Stickers that people have drawn for them. The device sends a wish in words, and maybe a sticker of
//! its owner's or a photo to go by, and gets one picture back. Neither is stored or logged here, and the painter,
//! OpenAI, is not told who asks. The words on a sticker are put there by the device.
use std::time::Duration;

use axum::{extract::State as Ctx, http::{header, StatusCode}, response::{IntoResponse, Response}, Json};
use base64::{prelude::BASE64_STANDARD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    accounts::Me,
    api::{bad, forbidden, Api, ApiError},
    clock, db, now_ms, State,
};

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
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG: &[u8] = b"\xff\xd8\xff";

/// Whoever draws. Only there once somebody has set it up.
pub struct Painter {
    way: Option<Way>,
    all_per_day: i64,
}

struct Way {
    http: reqwest::Client,
    host: String,
    key: String,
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
        let way = set("OPENAI_API_KEY").map(|key| Way {
            http: reqwest::Client::new(),
            host: set("OPENAI_HOST").unwrap_or_else(|| "https://api.openai.com".into()).trim_end_matches('/').into(),
            key,
        });
        Self { way, all_per_day: set("STICKERS_PER_DAY").and_then(|n| n.parse().ok()).unwrap_or(ALL_PER_DAY) }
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

/// A form with a file. Put together here, as the library cannot do it on Cloudflare in the same way.
fn form(fields: &[(&str, &str)], picture: &[u8]) -> (String, Vec<u8>) {
    let edge = format!("edge-{}", uuid::Uuid::new_v4().simple());
    let mut body = vec![];
    let (name, kind) = if picture.starts_with(JPEG) { ("photo.jpg", "image/jpeg") } else { ("sticker.png", "image/png") };
    for (name, value) in fields {
        body.extend(format!("--{edge}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").into_bytes());
    }
    body.extend(format!("--{edge}\r\nContent-Disposition: form-data; name=\"image[]\"; filename=\"{name}\"\r\nContent-Type: {kind}\r\n\r\n").into_bytes());
    body.extend(picture);
    body.extend(format!("\r\n--{edge}--\r\n").into_bytes());
    (format!("multipart/form-data; boundary={edge}"), body)
}

impl Way {
    async fn draw(&self, prompt: &str, from: Option<&[u8]>) -> Result<Vec<u8>, Failure> {
        let broken = |what: &str| Failure::Broken(what.into());
        let look = [("model", MODEL), ("prompt", prompt), ("size", "1024x1024"), ("quality", "medium"), ("background", "transparent"), ("output_format", "png")];
        let ask = match from {
            None => self.http.post(format!("{}/v1/images/generations", self.host)).json(&look.into_iter().collect::<std::collections::HashMap<_, _>>()),
            Some(picture) => {
                let (kind, body) = form(&look, picture);
                self.http.post(format!("{}/v1/images/edits", self.host)).header(header::CONTENT_TYPE, kind).body(body)
            }
        };
        let answer = ask.bearer_auth(&self.key).send().await.map_err(|_| broken("cannot be reached"))?;
        let status = answer.status().as_u16();
        let said: Value = answer.json().await.map_err(|_| Failure::Broken(format!("no JSON, {status}")))?;
        if status != 200 {
            let code = said["error"]["code"].as_str().unwrap_or_default();
            return Err(if matches!(code, "moderation_blocked" | "content_policy_violation") { Failure::Refused } else { Failure::Broken(format!("{status}")) });
        }
        let png = said["data"][0]["b64_json"].as_str().and_then(|b| BASE64_STANDARD.decode(b).ok()).filter(|p| p.starts_with(PNG) && p.len() <= MOST_PICTURE);
        png.ok_or_else(|| broken("no picture"))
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
async fn count(state: &State, user: &str, day: i64) -> Result<(), ApiError> {
    let full = |text| Err(ApiError(StatusCode::TOO_MANY_REQUESTS, text));
    let mut tx = state.write().await?;
    db::query("DELETE FROM painted WHERE day < ?").bind(day).execute(&mut *tx).await?;
    let mine: Option<i64> = db::query_scalar("SELECT n FROM painted WHERE user_id = ? AND day = ?").bind(user).bind(day).fetch_optional(&mut *tx).await?;
    let all: i64 = db::query_scalar("SELECT COALESCE(SUM(n), 0) FROM painted WHERE day = ?").bind(day).fetch_one(&mut *tx).await?;
    if mine.unwrap_or(0) >= PER_DAY {
        return full("今日作れる枚数を使い切りました。明日の朝9時を過ぎてから、またお試しください");
    }
    if all >= state.painter.all_per_day {
        return full("今日は混み合っていて、もう作れません。明日の朝9時を過ぎてから、またお試しください");
    }
    db::query("INSERT OR REPLACE INTO painted (user_id, day, n) VALUES (?, ?, ?)").bind(user).bind(day).bind(mine.unwrap_or(0) + 1).execute(&mut *tx).await?;
    tx.commit().await?;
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

pub async fn draw(Ctx(state): Ctx<State>, me: Me, Json(asked): Json<Wish>) -> Result<Response, ApiError> {
    may_ask(&me)?;
    let wish = asked.wish.trim();
    if wish.is_empty() || wish.chars().count() > MOST_WISH {
        return Err(bad("どんな絵にするかを、300文字までで書いてください"));
    }
    let from = match &asked.from {
        None => None,
        Some(text) => Some(BASE64_STANDARD.decode(text).ok().filter(|p| (p.starts_with(PNG) || p.starts_with(JPEG)) && p.len() <= MOST_MODEL).ok_or(bad("もとにする絵を読み取れません"))?),
    };
    let way = state.painter.way.as_ref().ok_or(ApiError(StatusCode::SERVICE_UNAVAILABLE, "スタンプを作る AI がまだ接続されていません"))?;
    let day = today();
    count(&state, &me.0.id, day).await?;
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
