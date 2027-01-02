//! Who someone is, and which of their devices may act for them.
//!
//! A phone number or an Apple account proves who is asking. That alone shows nothing: the device
//! must also be on the person's signed list, which only their other devices or their recovery
//! code can add to. The server checks the list too, but holds no key that could change it.

use std::collections::{HashMap, HashSet};

use axum::{
    extract::{FromRequestParts, State as Ctx},
    http::{header, request::Parts, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use keys::{hex, DeviceList};
use rand::{rngs::OsRng, Rng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use crate::db::{self, from_row, Conn, Db};
use uuid::Uuid;

use crate::{
    envelopes, figures::is_another_day, api::{bad, check_handle, check_name, count_search, forbidden, insert_user, missing, Api, ApiError},
    hub::Event,
    now_ms, push,
    store::User,
    switches::Part,
    State, Who,
};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

const CODE_LASTS: i64 = 10 * MINUTE;
const CODE_TRIES: i64 = 5;
const TICKET_LASTS: i64 = 30 * MINUTE;
/// How long the devices still on the list have to object before someone starts over.
pub const RESTART_WAIT: i64 = DAY;
/// How long someone can change their mind about deleting their account.
pub const DELETE_WAIT: i64 = 7 * DAY;
/// Someone who began anew may still find their code. After this nothing is left to open with it.
const KEPT_AFTER_CLOSING: i64 = 90 * DAY;
/// A number can be given to someone new once its old owner has been away this long.
const NUMBER_FREE_AFTER: i64 = 90 * DAY;
const MOST_ENTRIES: usize = 300;
/// Few enough that the recovery code can always take every one of them off in one go.
const MOST_ACTIVE: usize = 20;
const MOST_WAITING: usize = 10;

/// How codes reach phones.
pub enum Sms {
    Off,
    /// Development only: prints the code in the server's log.
    Log,
    /// Tests only.
    Memory(std::sync::Mutex<HashMap<String, String>>),
}

impl Sms {
    fn send(&self, phone: &str, code: &str) {
        match self {
            Self::Off => {}
            Self::Log => tracing::warn!("development only: the code for {phone} is {code}"),
            Self::Memory(sent) => {
                sent.lock().unwrap().insert(phone.into(), code.into());
            }
        }
    }
}

pub fn denied() -> ApiError {
    ApiError(StatusCode::UNAUTHORIZED, "ログインしてください")
}
pub fn conflict(text: &'static str) -> ApiError {
    ApiError(StatusCode::CONFLICT, text)
}
fn too_many(text: &'static str) -> ApiError {
    ApiError(StatusCode::TOO_MANY_REQUESTS, text)
}

pub fn random() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(&bytes)
}

pub fn hash(text: &str) -> String {
    hex::encode(&Sha256::digest(text.as_bytes()))
}

// ---- sessions ----

/// Someone signed in on some device, which may still be waiting to be let in.
pub struct Visitor {
    pub user: User,
    pub device: Option<String>,
    pub active: bool,
}

/// Someone, and when their device was last used.
struct Seen(Visitor, i64);

impl db::FromRow for Seen {
    fn from_row(row: &mut db::Row) -> db::Result<Self> {
        Ok(Self(Visitor { user: db::FromRow::from_row(row)?, device: row.get("device")?, active: row.get("active")? }, row.get("seen_at")?))
    }
}

impl FromRequestParts<State> for Visitor {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &State) -> Result<Self, ApiError> {
        let token = parts.headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
        let Some(token) = token else { return Err(denied()) };
        let found: Option<Seen> = db::query_as(
            "SELECT u.id, u.handle, u.name, u.kind, u.owner_id, s.device, COALESCE(d.seen_at, 0) AS seen_at,
                    COALESCE(d.active, 0) AS active
             FROM sessions s JOIN users u ON u.id = s.user_id LEFT JOIN devices d ON d.key = s.device WHERE s.token_hash = ?",
        )
        .bind(hash(token))
        .fetch_optional(&state.db)
        .await?;
        let Seen(visitor, seen) = found.ok_or_else(denied)?;
        // Only the app itself asks for the home screen. A phone in a drawer goes on fetching what it
        // is rung for, and that does not mean that anybody uses it.
        if let Some(device) = visitor.device.as_ref().filter(|_| visitor.active && (now_ms() - seen > HOUR || is_another_day(now_ms(), seen)) && parts.uri.path() == "/v1/home") {
            db::query("UPDATE devices SET seen_at = ? WHERE key = ?").bind(now_ms()).bind(device).execute(&state.db).await?;
        }
        Ok(visitor)
    }
}

/// Anyone who may read and write: a bot, or a person, on a device from their list.
pub struct Me(pub User, pub Option<String>);

impl FromRequestParts<State> for Me {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &State) -> Result<Self, ApiError> {
        let visitor = Visitor::from_request_parts(parts, state).await?;
        if visitor.active { Ok(Self(visitor.user, visitor.device)) } else { Err(forbidden("この端末は、まだ許可されていません")) }
    }
}

/// Things that change an account or bring people together. Bots may read, send and connect.
pub fn only_people(user: &User) -> Result<(), ApiError> {
    if user.kind == "human" { Ok(()) } else { Err(forbidden("ボットにはできない操作です")) }
}

pub struct Human(pub User);

impl FromRequestParts<State> for Human {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &State) -> Result<Self, ApiError> {
        let Me(user, _) = Me::from_request_parts(parts, state).await?;
        only_people(&user)?;
        Ok(Self(user))
    }
}

#[derive(Serialize)]
pub struct Session {
    pub token: String,
    pub user: User,
    /// False while the device waits to be let in.
    pub active: bool,
}

pub async fn issue_token(db: &mut Conn, user_id: &str, device: Option<&str>) -> db::Result<String> {
    let token = random();
    if device.is_some() {
        db::query("DELETE FROM sessions WHERE device = ?").bind(device).execute(&mut *db).await?;
    }
    db::query("INSERT INTO sessions (token_hash, user_id, device) VALUES (?, ?, ?)")
        .bind(hash(&token))
        .bind(user_id)
        .bind(device)
        .execute(db)
        .await?;
    Ok(token)
}

/// Ends the session only. A device leaves for good by being taken off the list.
pub async fn logout(Ctx(state): Ctx<State>, visitor: Visitor, headers: axum::http::HeaderMap) -> Api<Value> {
    let token = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    let mut tx = state.write().await?;
    db::query("DELETE FROM sessions WHERE token_hash = ?").bind(token.map(hash)).execute(&mut *tx).await?;
    // One that was still waiting gives up its place, and with it any wish to start over.
    let gave_up = db::query("DELETE FROM devices WHERE key = ? AND active = 0").bind(&visitor.device).execute(&mut *tx).await?;
    if let Some(device) = &visitor.device {
        push::forget(&mut tx, device).await?;
    }
    sweep(&mut tx, &visitor.user.id).await?;
    tx.commit().await?;
    if gave_up.rows_affected() > 0 {
        state.hub.send(&visitor.user.id, Event::Refresh);
    }
    if let Some(device) = &visitor.device {
        state.hub.hang_up(&visitor.user.id, device);
    }
    Ok(Json(json!({})))
}

/// Inside a transaction from `State::write`: whether this device is still on the list.
pub async fn still_active(tx: &mut Conn, device: &Option<String>) -> Result<(), ApiError> {
    let active: Option<bool> = db::query_scalar("SELECT active FROM devices WHERE key = ?").bind(device).fetch_optional(tx).await?;
    if active == Some(true) { Ok(()) } else { Err(denied()) }
}

// ---- proving who you are ----

/// `google` is the client id that the app needs for asking Google. It is not a secret.
pub async fn methods(Ctx(state): Ctx<State>) -> Json<Value> {
    let of = |who| state.signers.iter().find(|s| s.who == who);
    Json(json!({ "phone": !matches!(state.sms, Sms::Off), "apple": of(Who::Apple).is_some(), "google": of(Who::Google).map(|s| &s.audience), "tachyon": state.member.is_some() }))
}

/// Shown once after a phone number, or an account at Apple, Google or Tachyon, was proved. Good for one sign-in.
#[derive(Serialize)]
pub struct Ticket {
    ticket: String,
    /// The account it leads to, or the id for a new one.
    account: String,
    user: Option<User>,
}

pub async fn write_ticket(state: &State, kind: &str, subject: &str) -> Result<Ticket, ApiError> {
    let user: Option<User> = db::query_as(
        "SELECT u.id, u.handle, u.name, u.kind, u.owner_id FROM users u JOIN logins l ON l.user_id = u.id WHERE l.kind = ? AND l.subject = ?",
    )
    .bind(kind)
    .bind(subject)
    .fetch_optional(&state.db)
    .await?;
    let ticket = random();
    let account = user.as_ref().map_or_else(|| Uuid::new_v4().to_string(), |u| u.id.clone());
    db::query("DELETE FROM tickets WHERE expires_at <= ?").bind(now_ms()).execute(&state.db).await?;
    db::query("INSERT INTO tickets (hash, kind, subject, account, expires_at) VALUES (?, ?, ?, ?, ?)")
        .bind(hash(&ticket))
        .bind(kind)
        .bind(subject)
        .bind(&account)
        .bind(now_ms() + TICKET_LASTS)
        .execute(&state.db)
        .await?;
    Ok(Ticket { ticket, account, user })
}

struct Proved {
    kind: String,
    subject: String,
    account: String,
}
from_row!(Proved { kind, subject, account });

const OLD_TICKET: ApiError = ApiError(StatusCode::GONE, "時間が経ちすぎました。もう一度確認してください");

/// Uses the ticket up.
async fn redeem(tx: &mut Conn, ticket: &str) -> Result<Proved, ApiError> {
    let proved: Option<Proved> =
        db::query_as("SELECT kind, subject, account FROM tickets WHERE hash = ? AND expires_at > ?").bind(hash(ticket)).bind(now_ms()).fetch_optional(&mut *tx).await?;
    let proved = proved.ok_or(OLD_TICKET)?;
    db::query("DELETE FROM tickets WHERE hash = ?").bind(hash(ticket)).execute(tx).await?;
    Ok(proved)
}

async fn owner(tx: &mut Conn, kind: &str, subject: &str) -> db::Result<Option<String>> {
    db::query_scalar("SELECT user_id FROM logins WHERE kind = ? AND subject = ?").bind(kind).bind(subject).fetch_optional(tx).await
}

/// A Japanese mobile number in international form.
pub fn phone(text: &str) -> Option<String> {
    let digits: String = text
        .chars()
        .filter_map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32),
            '＋' => Some('+'),
            c if c.is_ascii_digit() || c == '+' => Some(c),
            ' ' | '\u{3000}' | '-' | 'ー' | '−' | '‐' | '－' | '(' | ')' => None,
            _ => Some('?'),
        })
        .collect();
    let national = match digits.strip_prefix("+81") {
        Some(rest) => rest.strip_prefix('0').unwrap_or(rest),
        None => digits.strip_prefix('0')?,
    };
    let mobile = national.len() == 10
        && national.bytes().all(|b| b.is_ascii_digit())
        && ["60", "70", "80", "90"].iter().any(|p| national.starts_with(p));
    mobile.then(|| format!("+81{national}"))
}

#[derive(Deserialize)]
pub struct Phone {
    phone: String,
}

/// Development only: marks requests from the one real phone that `DEVICE_IP` names. No SMS reaches
/// it, so it is told its code.
#[derive(Clone, Copy)]
pub struct TrialPhone;

/// Always answers the same, whether or not the number has an account.
pub async fn send_code(Ctx(state): Ctx<State>, trial: Option<Extension<TrialPhone>>, Json(input): Json<Phone>) -> Api<Value> {
    if matches!(state.sms, Sms::Off) {
        return Err(ApiError(StatusCode::SERVICE_UNAVAILABLE, "電話番号でのログインは、まだ使えません"));
    }
    let phone = phone(&input.phone).ok_or(bad("携帯電話の番号を、0から入力してください"))?;
    let now = now_ms();
    // In turn, so that requests at the same moment cannot pass the limits together.
    let mut tx = state.write().await?;
    db::query("DELETE FROM sms WHERE sent_at < ?").bind(now - DAY).execute(&mut *tx).await?;
    let own: Vec<i64> = db::query_scalar("SELECT sent_at FROM sms WHERE phone = ?").bind(&phone).fetch_all(&mut *tx).await?;
    let all: i64 = db::query_scalar("SELECT COUNT(*) FROM sms WHERE sent_at > ?").bind(now - HOUR).fetch_one(&mut *tx).await?;
    let since = |time: i64| own.iter().filter(|at| **at > now - time).count();
    if since(MINUTE / 2) > 0 || since(HOUR) >= 5 || since(DAY) >= 10 || all >= state.sms_per_hour {
        return Err(too_many("確認コードの送信が続いています。しばらく待ってからお試しください"));
    }
    db::query("INSERT INTO sms (phone, sent_at) VALUES (?, ?)").bind(&phone).bind(now).execute(&mut *tx).await?;
    tx.commit().await?;
    let code = format!("{:06}", OsRng.gen_range(0..1_000_000));
    let request = random();
    db::query("DELETE FROM phone_codes WHERE expires_at <= ?").bind(now).execute(&state.db).await?;
    db::query("INSERT INTO phone_codes (request, phone, hash, tries, expires_at) VALUES (?, ?, ?, 0, ?)")
        .bind(hash(&request))
        .bind(&phone)
        .bind(hash(&format!("{phone}:{code}")))
        .bind(now + CODE_LASTS)
        .execute(&state.db)
        .await?;
    state.sms.send(&phone, &code);
    let mut reply = json!({ "request": request });
    if trial.is_some() && matches!(state.sms, Sms::Log) {
        reply["shown"] = json!(code);
    }
    Ok(Json(reply))
}

#[derive(Deserialize)]
pub struct PhoneCode {
    request: String,
    code: String,
}

pub async fn check_code(Ctx(state): Ctx<State>, Json(input): Json<PhoneCode>) -> Api<Ticket> {
    let request = hash(&input.request);
    let mut tx = state.write().await?;
    let kept: Option<(String, String)> = db::query_as("SELECT phone, hash FROM phone_codes WHERE request = ? AND tries < ? AND expires_at > ?")
        .bind(&request)
        .bind(CODE_TRIES)
        .bind(now_ms())
        .fetch_optional(&mut *tx)
        .await?;
    let Some((phone, kept)) = kept else { return Err(ApiError(StatusCode::GONE, "この確認コードは使えなくなりました。もう一度送ってください")) };
    let right = kept == hash(&format!("{phone}:{}", input.code.trim()));
    let done = if right { "DELETE FROM phone_codes WHERE request = ?" } else { "UPDATE phone_codes SET tries = tries + 1 WHERE request = ?" };
    db::query(done).bind(&request).execute(&mut *tx).await?;
    // Also after a wrong one, which has to count.
    tx.commit().await?;
    if !right {
        return Err(bad("確認コードが違います"));
    }
    Ok(Json(write_ticket(&state, "phone", &phone).await?))
}

pub async fn nonce(Ctx(state): Ctx<State>) -> Api<Value> {
    let nonce = random();
    db::query("DELETE FROM nonces WHERE expires_at <= ?").bind(now_ms()).execute(&state.db).await?;
    db::query("INSERT INTO nonces (hash, expires_at) VALUES (?, ?)")
        .bind(hash(&nonce))
        .bind(now_ms() + CODE_LASTS)
        .execute(&state.db)
        .await?;
    // The app hands Apple or Google only the hash, and they sign it.
    Ok(Json(json!({ "nonce": hash(&nonce) })))
}

#[derive(Deserialize)]
pub struct IdentityToken {
    token: String,
}

pub async fn check_apple(Ctx(state): Ctx<State>, Json(input): Json<IdentityToken>) -> Api<Ticket> {
    check_token(&state, Who::Apple, &input.token, ["Apple でのログインは、まだ使えません", "Apple での確認ができませんでした。もう一度お試しください"]).await
}

pub async fn check_google(Ctx(state): Ctx<State>, Json(input): Json<IdentityToken>) -> Api<Ticket> {
    check_token(&state, Who::Google, &input.token, ["Google でのログインは、まだ使えません", "Google での確認ができませんでした。もう一度お試しください"]).await
}

async fn check_token(state: &State, who: Who, token: &str, [off, not_so]: [&'static str; 2]) -> Api<Ticket> {
    let signer = state.signers.iter().find(|s| s.who == who).ok_or(ApiError(StatusCode::SERVICE_UNAVAILABLE, off))?;
    let failed = || ApiError(StatusCode::UNAUTHORIZED, not_so);
    let claims = signer.verify(token).await.map_err(|error| {
        tracing::warn!(%error, who = who.name(), "sign-in");
        failed()
    })?;
    let fresh = db::query("DELETE FROM nonces WHERE hash = ? AND expires_at > ?")
        .bind(&claims.nonce)
        .bind(now_ms())
        .execute(&state.db)
        .await?;
    if fresh.rows_affected() == 0 {
        return Err(failed());
    }
    Ok(Json(write_ticket(state, who.name(), &claims.sub).await?))
}

#[derive(Deserialize)]
pub struct JustTicket {
    ticket: String,
}

/// The number used to be someone else's. Only once they have been away for long.
pub async fn separate(Ctx(state): Ctx<State>, Json(input): Json<JustTicket>) -> Api<Ticket> {
    let mut tx = state.write().await?;
    let proved = redeem(&mut tx, &input.ticket).await?;
    let before = owner(&mut tx, &proved.kind, &proved.subject).await?;
    let away = db::query(
        "DELETE FROM logins WHERE kind = 'phone' AND kind = ? AND subject = ?
         AND NOT EXISTS (SELECT 1 FROM devices d WHERE d.user_id = logins.user_id AND d.seen_at > ?)
         AND (SELECT created_at FROM users WHERE id = logins.user_id) <= ?",
    )
    .bind(&proved.kind)
    .bind(&proved.subject)
    .bind(now_ms() - NUMBER_FREE_AFTER)
    .bind(now_ms() - NUMBER_FREE_AFTER)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if away == 0 {
        return Err(conflict("このアカウントは最近も使われているため、切り離せません"));
    }
    if let Some(before) = before {
        forget_waiting(&mut tx, &before).await?;
    }
    tx.commit().await?;
    Ok(Json(write_ticket(&state, &proved.kind, &proved.subject).await?))
}

/// Waiting devices that came in by a login which no longer leads to this account lose their place,
/// and with it any wish to start over.
async fn forget_waiting(tx: &mut Conn, user: &str) -> db::Result<()> {
    db::query(
        "DELETE FROM devices WHERE user_id = ? AND active = 0 AND NOT EXISTS
         (SELECT 1 FROM logins l WHERE l.user_id = devices.user_id AND l.kind = login_kind AND l.subject = login_subject)",
    )
    .bind(user)
    .execute(&mut *tx)
    .await?;
    sweep(tx, user).await
}

/// Ends what belongs to devices that are gone.
async fn sweep(tx: &mut Conn, user: &str) -> db::Result<()> {
    for table in ["sessions", "restarts"] {
        db::query(&format!("DELETE FROM {table} WHERE user_id = ? AND device NOT IN (SELECT key FROM devices)")).bind(user).execute(&mut *tx).await?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct NewLogin {
    ticket: String,
    /// By the person's key. A login is part of the way back, so a stolen phone cannot add its own.
    signature: String,
}

/// Adds a way to sign in, or replaces the one of the same kind.
pub async fn add_login(Ctx(state): Ctx<State>, Me(me, device): Me, Json(input): Json<NewLogin>) -> Api<Value> {
    only_people(&me)?;
    let mut tx = state.write().await?;
    let proved = redeem(&mut tx, &input.ticket).await?;
    still_active(&mut tx, &device).await?;
    match owner(&mut tx, &proved.kind, &proved.subject).await? {
        Some(id) if id == me.id => {}
        Some(_) => return Err(conflict("ほかのアカウントで使われています")),
        None => {
            let list: String = db::query_scalar("SELECT list FROM lists WHERE user_id = ?").bind(&me.id).fetch_one(&mut *tx).await?;
            keys::verify_login(&read_list(&list, &me.id)?.person, &me.id, &input.ticket, &hex::decode(&input.signature).unwrap_or_default())
                .map_err(|_| forbidden("ログイン方法を変えるには、復元コードが必要です"))?;
            set_login(&mut tx, &me.id, &proved).await?;
        }
    }
    tx.commit().await?;
    state.hub.send(&me.id, Event::Refresh);
    Ok(Json(json!({})))
}

// ---- signing up and in ----

#[derive(Deserialize)]
pub struct DeviceProof {
    device: String,
    device_name: String,
    signature: String,
}

impl DeviceProof {
    /// The device's key, once it has shown that it holds the other half.
    fn check(&self, ticket: &str) -> Result<String, ApiError> {
        let failed = || bad("端末の鍵を確かめられませんでした");
        let device = hex::decode(&self.device).ok_or_else(failed)?;
        let signature = hex::decode(&self.signature).ok_or_else(failed)?;
        keys::verify_sign_in(&device, ticket, &signature).map_err(|_| failed())?;
        Ok(hex::encode(&device))
    }

    fn name(&self) -> String {
        let name: String = self.device_name.trim().chars().filter(|c| !c.is_control()).take(40).collect();
        if name.is_empty() { "端末".into() } else { name }
    }
}

pub fn read_list(text: &str, account: &str) -> Result<DeviceList, ApiError> {
    let failed = || bad("端末の一覧を確かめられませんでした");
    let list: DeviceList = serde_json::from_str(text).map_err(|_| failed())?;
    if list.entries.len() > MOST_ENTRIES || list.account != account || list.verify().is_err() {
        return Err(failed());
    }
    Ok(list)
}

fn check_sealed(sealed: &str) -> Result<(), ApiError> {
    if hex::decode(sealed).is_some_and(|b| b.len() == 92) { Ok(()) } else { Err(bad("会話の控えを保存できませんでした")) }
}

#[derive(Deserialize)]
pub struct Signup {
    ticket: String,
    handle: String,
    name: String,
    #[serde(flatten)]
    proof: DeviceProof,
    list: String,
    sealed: String,
    #[serde(rename = "box")]
    code: String,
}

#[derive(Deserialize)]
pub struct Wish {
    ticket: String,
    handle: String,
}

/// Whether an ID can still be had, told while it is typed. Only to those who proved who they are,
/// and it leaves their ticket as it is. Signing up decides: somebody else may be quicker.
pub async fn check_free(Ctx(state): Ctx<State>, Json(input): Json<Wish>) -> Api<Value> {
    check_handle(&input.handle)?;
    let account: Option<String> =
        db::query_scalar("SELECT account FROM tickets WHERE hash = ? AND expires_at > ?").bind(hash(&input.ticket)).bind(now_ms()).fetch_optional(&state.db).await?;
    count_search(&state, &account.ok_or(OLD_TICKET)?)?;
    let taken: Option<i64> = db::query_scalar("SELECT 1 FROM users WHERE handle = ?").bind(&input.handle).fetch_optional(&state.db).await?;
    Ok(Json(json!({ "free": taken.is_none() })))
}

pub async fn signup(Ctx(state): Ctx<State>, Json(input): Json<Signup>) -> Api<Session> {
    state.switches.check(Part::Signup).await?;
    check_handle(&input.handle)?;
    let name = check_name(&input.name)?.to_owned();
    let device = input.proof.check(&input.ticket)?;
    check_sealed(&input.sealed)?;
    // Until it commits, a mistake in the form does not use the ticket up.
    let mut tx = state.write().await?;
    let proved = redeem(&mut tx, &input.ticket).await?;
    if owner(&mut tx, &proved.kind, &proved.subject).await?.is_some() {
        return Err(conflict("すでにアカウントがあります。もう一度確認してください"));
    }
    let list = read_list(&input.list, &proved.account)?;
    if list.active().map(hex::encode).collect::<Vec<_>>() != [device.clone()] {
        return Err(bad("端末の一覧を確かめられませんでした"));
    }
    let user = User { id: proved.account, handle: input.handle, name, kind: "human".into(), owner_id: None };
    insert_user(&mut tx, &user).await?;
    db::query("INSERT INTO logins (kind, subject, user_id) VALUES (?, ?, ?)")
        .bind(&proved.kind)
        .bind(&proved.subject)
        .bind(&user.id)
        .execute(&mut *tx)
        .await?;
    let login = (&*proved.kind, &*proved.subject);
    add_device(&mut tx, &user.id, &device, &input.proof.name(), login).await?;
    start_list(&mut tx, &list, &input.sealed, &input.code).await?;
    let token = issue_token(&mut tx, &user.id, Some(&device)).await?;
    tx.commit().await?;
    Ok(Json(Session { token, user, active: true }))
}

/// True if it was not there yet.
async fn add_device(tx: &mut Conn, user: &str, device: &str, name: &str, login: (&str, &str)) -> Result<bool, ApiError> {
    let owner: Option<String> = db::query_scalar("SELECT user_id FROM devices WHERE key = ?").bind(device).fetch_optional(&mut *tx).await?;
    if owner.as_ref().is_some_and(|o| o != user) {
        return Err(conflict("この端末は、ほかのアカウントで使われています"));
    }
    db::query(
        "INSERT INTO devices (key, user_id, name, login_kind, login_subject, active, added_at, seen_at) VALUES (?, ?, ?, ?, ?, 0, ?, 0)
         ON CONFLICT DO UPDATE SET name = excluded.name, login_kind = excluded.login_kind, login_subject = excluded.login_subject",
    )
    .bind(device)
    .bind(user)
    .bind(name)
    .bind(login.0)
    .bind(login.1)
    .bind(now_ms())
    .execute(&mut *tx)
    .await?;
    Ok(owner.is_none())
}

/// Stores the first list of a person, or of a person who starts over.
async fn start_list(tx: &mut Conn, list: &DeviceList, sealed: &str, code: &str) -> Result<(), ApiError> {
    let text = serde_json::to_string(list).map_err(|_| bad("端末の一覧を確かめられませんでした"))?;
    db::query("INSERT INTO lists (user_id, list) VALUES (?, ?) ON CONFLICT DO UPDATE SET list = excluded.list").bind(&list.account).bind(text).execute(&mut *tx).await?;
    crate::ledger::enter(tx, list).await?;
    db::query("INSERT INTO recovery (user_id, sealed) VALUES (?, ?)").bind(&list.account).bind(sealed).execute(&mut *tx).await?;
    crate::history::save_box(tx, &list.account, list, code).await?;
    apply(tx, list).await?;
    Ok(())
}

/// Lets in the devices on the list and signs the removed ones out. Returns those.
async fn apply(tx: &mut Conn, list: &DeviceList) -> db::Result<Vec<String>> {
    let active: HashSet<String> = list.active().map(hex::encode).collect();
    let known: Vec<(String, bool)> =
        db::query_as("SELECT key, active FROM devices WHERE user_id = ?").bind(&list.account).fetch_all(&mut *tx).await?;
    let mut gone = vec![];
    for (key, was_active) in known {
        if active.contains(&key) {
            if !was_active {
                db::query("UPDATE devices SET active = 1, seen_at = ? WHERE key = ?").bind(now_ms()).bind(&key).execute(&mut *tx).await?;
            }
        } else if was_active || hex::decode(&key).is_some_and(|k| list.knows(&k)) {
            db::query("DELETE FROM sessions WHERE device = ?").bind(&key).execute(&mut *tx).await?;
            db::query("DELETE FROM devices WHERE key = ?").bind(&key).execute(&mut *tx).await?;
            envelopes::forget_device(tx, &key).await?;
            gone.push(key);
        }
    }
    Ok(gone)
}

#[derive(Deserialize)]
pub struct Signin {
    ticket: String,
    #[serde(flatten)]
    proof: DeviceProof,
}

/// Signs a device in to an account that exists. Unless it is on the list, it can only wait.
pub async fn signin(Ctx(state): Ctx<State>, Json(input): Json<Signin>) -> Result<Response, ApiError> {
    let device = input.proof.check(&input.ticket)?;
    let mut tx = state.write().await?;
    let proved = redeem(&mut tx, &input.ticket).await?;
    let user: User = db::query_as(
        "SELECT u.id, u.handle, u.name, u.kind, u.owner_id FROM users u JOIN logins l ON l.user_id = u.id
         WHERE l.kind = ? AND l.subject = ? AND u.id = ?",
    )
    .bind(&proved.kind)
    .bind(&proved.subject)
    .bind(&proved.account)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(missing("アカウントが見つかりません。もう一度確認してください"))?;
    let text: String = db::query_scalar("SELECT list FROM lists WHERE user_id = ?").bind(&user.id).fetch_one(&mut *tx).await?;
    let list = read_list(&text, &user.id)?;
    let key = hex::decode(&device).unwrap_or_default();
    let active = list.is_active(&key);
    if !active && list.knows(&key) {
        // With the proof, so that the device need not take our word for it.
        let body = json!({ "error": "この端末は外されています。新しい鍵で入り直してください", "list": text });
        return Ok((StatusCode::CONFLICT, Json(body)).into_response());
    }
    let is_new = add_device(&mut tx, &user.id, &device, &input.proof.name(), (&proved.kind, &proved.subject)).await?;
    if active {
        db::query("UPDATE devices SET active = 1, seen_at = ? WHERE key = ?").bind(now_ms()).bind(&device).execute(&mut *tx).await?;
    } else {
        // The oldest waiting devices make room, so that attempts do not pile up.
        let waiting: Vec<String> = db::query_scalar("SELECT key FROM devices WHERE user_id = ? AND active = 0 ORDER BY key = ? DESC, added_at DESC")
            .bind(&user.id)
            .bind(&device)
            .fetch_all(&mut *tx)
            .await?;
        for key in waiting.iter().skip(MOST_WAITING) {
            db::query("DELETE FROM devices WHERE key = ?").bind(key).execute(&mut *tx).await?;
        }
        sweep(&mut tx, &user.id).await?;
    }
    let token = issue_token(&mut tx, &user.id, Some(&device)).await?;
    tx.commit().await?;
    if !active {
        state.hub.send(&user.id, Event::Refresh);
        if is_new {
            push::warn(&state, &user.id, None, "device", push::DEVICE);
        }
    }
    Ok(Json(Session { token, user, active }).into_response())
}

// ---- devices and keys ----

#[derive(Serialize)]
pub struct DeviceView {
    key: String,
    name: String,
    active: bool,
    added_at: i64,
    seen_at: i64,
}
from_row!(DeviceView { key, name, active, added_at, seen_at });

#[derive(Serialize)]
pub struct Restart {
    device: String,
    ready_at: i64,
}
from_row!(Restart { device, ready_at });

#[derive(Serialize)]
pub struct Keys {
    /// Another one than before, once this device has begun anew.
    user: User,
    active: bool,
    list: String,
    sealed: String,
    devices: Vec<DeviceView>,
    restart: Option<Restart>,
    /// The number to sign in with, all but its end hidden, and whether Apple and Google can be used.
    phone: Option<String>,
    apple: bool,
    google: bool,
    /// Whether they are a member of our directory at Tachyon, and can be asked about there. Then that is where they leave.
    tachyon: bool,
    /// The number of the current recovery code's box, and the key of the history sealed for it.
    code_n: i64,
    code_parcel: Option<String>,
    leaves_at: i64,
}

pub async fn my_list(db: &Db, user: &str) -> db::Result<Option<String>> {
    db::query_scalar("SELECT list FROM lists WHERE user_id = ?").bind(user).fetch_optional(db).await
}

/// All that a waiting device may see. The names of the other devices help to choose which was lost.
pub async fn keys(Ctx(state): Ctx<State>, visitor: Visitor) -> Api<Keys> {
    let (db, id) = (&state.db, &visitor.user.id);
    if visitor.user.kind != "human" {
        return Err(forbidden("ボットにはできない操作です"));
    }
    let logins: Vec<(String, String)> = db::query_as("SELECT kind, subject FROM logins WHERE user_id = ?").bind(id).fetch_all(db).await?;
    let code_parcel = crate::history::for_code(&mut *db.acquire().await?, id).await?;
    Ok(Json(Keys {
        active: visitor.active,
        list: my_list(db, id).await?.unwrap_or_default(),
        sealed: db::query_scalar("SELECT sealed FROM recovery WHERE user_id = ?").bind(id).fetch_one(db).await?,
        devices: db::query_as("SELECT key, name, active, added_at, seen_at FROM devices WHERE user_id = ? ORDER BY active DESC, added_at")
            .bind(id)
            .fetch_all(db)
            .await?,
        restart: db::query_as("SELECT device, ready_at FROM restarts WHERE user_id = ?").bind(id).fetch_optional(db).await?,
        phone: logins.iter().find(|l| l.0 == "phone").map(|l| format!("…{}", &l.1[l.1.len() - 4..])),
        apple: logins.iter().any(|l| l.0 == "apple"),
        google: logins.iter().any(|l| l.0 == "google"),
        tachyon: state.member.as_ref().is_some_and(|m| logins.iter().any(|l| l.0 == "tachyon" && m.within(&l.1).is_some())),
        code_n: db::query_scalar("SELECT CAST(COALESCE(JSON_EXTRACT(box, '$.n'), 0) AS INTEGER) FROM recovery WHERE user_id = ?").bind(id).fetch_one(db).await?,
        code_parcel,
        leaves_at: db::query_scalar("SELECT leaves_at FROM users WHERE id = ?").bind(id).fetch_one(db).await?,
        user: visitor.user.clone(),
    }))
}

#[derive(Deserialize)]
pub struct NewList {
    list: String,
    /// A new package, when a device was lost.
    swap: Option<NewSealed>,
    /// The key of the history, which the recovery code has passed on to this device.
    parcel: Option<String>,
}

#[derive(Deserialize)]
pub struct NewSealed {
    sealed: String,
    /// The package it replaces, so that two devices cannot overwrite each other's.
    old: String,
    /// By the person's key. A stolen phone alone cannot take the way back from its owner.
    signature: String,
    #[serde(rename = "box")]
    code: String,
}

async fn swap_sealed(tx: &mut Conn, id: &str, list: &DeviceList, new: &NewSealed) -> Result<(), ApiError> {
    check_sealed(&new.sealed)?;
    let signature = hex::decode(&new.signature).unwrap_or_default();
    keys::verify_swap(&list.person, id, &new.old, &new.sealed, &signature).map_err(|_| forbidden("復元コードを確かめられませんでした"))?;
    let changed = db::query("UPDATE recovery SET sealed = ? WHERE user_id = ? AND sealed = ?")
        .bind(&new.sealed)
        .bind(id)
        .bind(&new.old)
        .execute(&mut *tx)
        .await?;
    if changed.rows_affected() == 0 {
        return Err(conflict("ほかの端末で変更がありました。もう一度お試しください"));
    }
    crate::history::save_box(tx, id, list, &new.code).await
}

/// A stolen phone could fill the list. Room stays for removals, and above that for the person's key.
fn has_room(list: &DeviceList, from: usize) -> bool {
    let new = &list.entries[from..];
    let most = if new.iter().any(|e| e.by.is_none()) {
        MOST_ENTRIES
    } else if new.iter().all(|e| e.removed) {
        MOST_ENTRIES - 50
    } else {
        MOST_ENTRIES - 100
    };
    let grows = new.iter().any(|e| !e.removed && e.by.is_some());
    list.entries.len() <= most && !(grows && list.active().count() > MOST_ACTIVE)
}

/// Stores a longer list. Its signatures say who may do that, so a waiting device can also bring
/// one that the recovery code has signed.
pub async fn put_list(Ctx(state): Ctx<State>, visitor: Visitor, Json(input): Json<NewList>) -> Api<Value> {
    only_people(&visitor.user)?;
    let (Some(device), id) = (visitor.device, visitor.user.id) else { return Err(denied()) };
    let list = read_list(&input.list, &id)?;
    let behind = || conflict("ほかの端末で変更がありました。もう一度お試しください");
    let old = my_list(&state.db, &id).await?.ok_or_else(behind)?;
    let before = read_list(&old, &id)?;
    if !list.extends(&before) || list.version() == before.version() {
        return Err(behind());
    }
    if !has_room(&list, before.entries.len()) {
        return Err(bad("端末の変更が多すぎます。復元コードを使って整理してください"));
    }
    let text = serde_json::to_string(&list).map_err(|_| behind())?;
    let mut tx = state.write().await?;
    let changed = db::query("UPDATE lists SET list = ? WHERE user_id = ? AND list = ?").bind(&text).bind(&id).bind(&old).execute(&mut *tx).await?;
    if changed.rows_affected() == 0 {
        return Err(behind());
    }
    crate::ledger::enter(&mut tx, &list).await?;
    let mine = hex::decode(&device).is_some_and(|d| list.is_active(&d));
    if let Some(swap) = &input.swap {
        swap_sealed(&mut tx, &id, &list, swap).await?;
    }
    let gone = apply(&mut tx, &list).await?;
    if let Some(parcel) = &input.parcel {
        // Getting in matters more than the history, which can also come another way.
        match crate::history::pass_on(&mut tx, &id, &device, parcel).await {
            Err(e) if e.0 != StatusCode::BAD_REQUEST => return Err(e),
            _ => {}
        }
    }
    // Whoever could sign this has the account in hand, so nobody needs to start it over.
    db::query("DELETE FROM restarts WHERE user_id = ?").bind(&id).execute(&mut *tx).await?;
    tx.commit().await?;
    tell(&state, &id, &gone, &[]).await?;
    Ok(Json(json!({ "active": mine })))
}

/// Tells everyone who trusts this person's devices, and hangs up on the removed ones.
pub async fn tell(state: &State, id: &str, gone: &[String], bots: &[String]) -> db::Result<()> {
    for bot in bots {
        state.hub.hang_up_all(bot);
    }
    for device in gone {
        state.hub.hang_up(id, device);
    }
    tell_friends(state, id).await
}

async fn tell_friends(state: &State, id: &str) -> db::Result<()> {
    for other in around(&mut *state.db.acquire().await?, id).await?.iter().map(|o| &**o).chain([id]).collect::<HashSet<_>>() {
        state.hub.send(other, Event::Refresh);
    }
    Ok(())
}

/// Everyone who has to do with this person.
async fn around(tx: &mut Conn, id: &str) -> db::Result<Vec<String>> {
    db::query_scalar(
        "SELECT friend_id FROM friends WHERE user_id = ?
         UNION SELECT o.user_id FROM members m JOIN members o ON o.room_id = m.room_id WHERE m.user_id = ?",
    )
    .bind(id)
    .bind(id)
    .fetch_all(tx)
    .await
}

pub async fn put_sealed(Ctx(state): Ctx<State>, Human(me): Human, Json(input): Json<NewSealed>) -> Api<Value> {
    let list = read_list(&my_list(&state.db, &me.id).await?.unwrap_or_default(), &me.id)?;
    let mut tx = state.write().await?;
    swap_sealed(&mut tx, &me.id, &list, &input).await?;
    tx.commit().await?;
    state.hub.send(&me.id, Event::Refresh);
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
pub struct NewStart {
    /// Of an account with a new number, which the device has chosen.
    list: String,
    sealed: String,
    #[serde(rename = "box")]
    code: String,
}

/// Everything is lost: asks to begin again under a new key. Friends will be warned.
pub async fn ask_restart(Ctx(state): Ctx<State>, visitor: Visitor, Json(input): Json<NewStart>) -> Api<Restart> {
    only_people(&visitor.user)?;
    let id = &visitor.user.id;
    let Some(device) = visitor.device.filter(|_| !visitor.active) else { return Err(bad("この端末は、すでに使えます")) };
    let account = serde_json::from_str::<DeviceList>(&input.list).map(|l| l.account).unwrap_or_default();
    // As the server itself would make one. A bot's number, which follows from a key, is none.
    let is_proper = Uuid::parse_str(&account).is_ok_and(|u| u.get_version_num() == 4 && u.to_string() == account);
    if !is_proper || db::query_scalar::<i64>("SELECT 1 FROM users WHERE id = ?").bind(&account).fetch_optional(&state.db).await?.is_some() {
        return Err(bad("新しいアカウントを用意できませんでした。もう一度お試しください"));
    }
    let list = read_list(&input.list, &account)?;
    check_sealed(&input.sealed)?;
    serde_json::from_str::<keys::CodeBox>(&input.code).ok().filter(|c| c.verify(&account, &list).is_ok()).ok_or(bad("復元コードを確かめられませんでした"))?;
    if list.active().map(hex::encode).collect::<Vec<_>>() != [device.clone()] {
        return Err(bad("端末の一覧を確かめられませんでした"));
    }
    // Even with no device left to object: the owner may only have signed out, and have the code.
    let ready_at = now_ms() + RESTART_WAIT;
    let mut tx = state.write().await?;
    // It may have been let in, or shown out, a moment ago.
    let waits: bool = db::query_scalar("SELECT EXISTS (SELECT 1 FROM devices WHERE key = ? AND user_id = ? AND active = 0)").bind(&device).bind(id).fetch_one(&mut *tx).await?;
    if !waits {
        return Err(bad("この端末は、すでに使えます"));
    }
    let before: Option<(String, i64)> = db::query_as("SELECT device, ready_at FROM restarts WHERE user_id = ?").bind(id).fetch_optional(&mut *tx).await?;
    let again = before.filter(|b| b.0 == device);
    // Asking again does not shorten the wait, nor does it lengthen one's own.
    let ready_at = again.as_ref().map_or(ready_at, |b| b.1.min(ready_at));
    db::query(
        "INSERT INTO restarts (user_id, device, list, sealed, ready_at, account, box) VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO UPDATE SET
         device = excluded.device, list = excluded.list, sealed = excluded.sealed, ready_at = excluded.ready_at, account = excluded.account, box = excluded.box",
    )
    .bind(id)
    .bind(&device)
    .bind(&input.list)
    .bind(&input.sealed)
    .bind(ready_at)
    .bind(&account)
    .bind(&input.code)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    state.hub.send(id, Event::Refresh);
    if again.is_none() {
        push::warn(&state, id, None, "restart", push::RESTART);
    }
    Ok(Json(Restart { device, ready_at }))
}

/// From a device on the list, stops whoever is starting over and shows them out. From the asking
/// device, gives up.
pub async fn cancel_restart(Ctx(state): Ctx<State>, visitor: Visitor) -> Api<Value> {
    only_people(&visitor.user)?;
    let id = &visitor.user.id;
    let mut tx = state.write().await?;
    if visitor.active && visitor.device.is_some() {
        db::query("DELETE FROM devices WHERE active = 0 AND key = (SELECT device FROM restarts WHERE user_id = ?)").bind(id).execute(&mut *tx).await?;
        db::query("DELETE FROM restarts WHERE user_id = ?").bind(id).execute(&mut *tx).await?;
        sweep(&mut tx, id).await?;
    } else {
        db::query("DELETE FROM restarts WHERE user_id = ? AND device = ?").bind(id).bind(&visitor.device).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    state.hub.send(id, Event::Refresh);
    Ok(Json(json!({})))
}

/// Begins anew. The number of the account is a new one, so for everybody's devices this is somebody
/// else, whom they have to accept first. Safe to repeat.
pub async fn finish_restart(Ctx(state): Ctx<State>, visitor: Visitor) -> Api<Value> {
    let old = visitor.user;
    if visitor.active {
        // Either the answer to this got lost, or the device was let in after all.
        let begun: bool = db::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE successor = ?)").bind(&old.id).fetch_one(&state.db).await?;
        return if begun { Ok(Json(json!({ "user": old }))) } else { Err(conflict("この端末は、すでに使えます")) };
    }
    let mut tx = state.write().await?;
    let ready: Option<(String, String, String, String, String)> = db::query_as(
        "SELECT device, account, list, sealed, box FROM restarts WHERE user_id = ? AND device = ? AND ready_at <= ?
         AND EXISTS (SELECT 1 FROM devices d WHERE d.key = restarts.device AND d.active = 0)",
    )
    .bind(&old.id)
    .bind(&visitor.device)
    .bind(now_ms())
    .fetch_optional(&mut *tx)
    .await?;
    let Some((device, account, list, sealed, code)) = ready else { return Err(conflict("まだ始められません")) };
    db::query("DELETE FROM restarts WHERE user_id = ?").bind(&old.id).execute(&mut *tx).await?;
    let list = read_list(&list, &account)?;
    let user = User { id: account, handle: old.handle.clone(), name: old.name.clone(), kind: "human".into(), owner_id: None };
    let friends: Vec<String> = db::query_scalar("SELECT f.friend_id FROM friends f JOIN users u ON u.id = f.friend_id WHERE f.user_id = ? AND f.status = 'accepted' AND u.kind = 'human'").bind(&old.id).fetch_all(&mut *tx).await?;
    // Frees the ID first. Nobody can choose or look up one like this.
    db::query("UPDATE users SET handle = '~' || id WHERE id = ?").bind(&old.id).execute(&mut *tx).await?;
    insert_user(&mut tx, &user).await?;
    db::query("UPDATE logins SET user_id = ? WHERE user_id = ?").bind(&user.id).bind(&old.id).execute(&mut *tx).await?;
    for query in ["UPDATE devices SET user_id = ? WHERE user_id = ? AND key = ?", "UPDATE sessions SET user_id = ? WHERE user_id = ? AND device = ?"] {
        db::query(query).bind(&user.id).bind(&old.id).bind(&device).execute(&mut *tx).await?;
    }
    // Whoever turned them away has still done so.
    db::query("INSERT OR IGNORE INTO removals (user_id, friend_id) SELECT user_id, ? FROM removals WHERE friend_id = ?").bind(&user.id).bind(&old.id).execute(&mut *tx).await?;
    crate::operators::carry_over(&mut tx, &old.id, &user.id).await?;
    let gone = close(&mut tx, &old.id, Some(&user.id)).await?;
    start_list(&mut tx, &list, &sealed, &code).await?;
    for friend in friends {
        db::query("INSERT INTO friends (user_id, friend_id, status) VALUES (?, ?, 'pending')").bind(&user.id).bind(friend).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    tell(&state, &old.id, &gone.0, &gone.1).await?;
    tell_friends(&state, &user.id).await?;
    Ok(Json(json!({ "user": user })))
}

/// Ends an account. Its rooms keep it as a member until the devices there have taken it out, and its
/// list stays, because without it they could not judge what it did. Returns its devices and bots.
pub async fn close(tx: &mut Conn, id: &str, successor: Option<&str>) -> db::Result<(Vec<String>, Vec<String>)> {
    let bots: Vec<String> = db::query_scalar("SELECT id FROM users WHERE owner_id = ? AND kind = 'bot'").bind(id).fetch_all(&mut *tx).await?;
    let mut devices: Vec<String> = vec![];
    for who in bots.iter().map(|b| &**b).chain([id]) {
        devices = db::query_scalar("SELECT key FROM devices WHERE user_id = ?").bind(who).fetch_all(&mut *tx).await?;
        for device in &devices {
            envelopes::forget_device(tx, device).await?;
        }
        for query in [
            "DELETE FROM devices WHERE user_id = ?",
            "DELETE FROM sessions WHERE user_id = ?",
            "DELETE FROM restarts WHERE user_id = ?",
            "DELETE FROM bots WHERE user_id = ?",
            "DELETE FROM friends WHERE ? IN (user_id, friend_id)",
            "DELETE FROM removals WHERE ? IN (user_id, friend_id)",
            "DELETE FROM joined WHERE ? IN (user_id, friend_id)",
            "DELETE FROM invites WHERE user_id = ?",
            // Nobody else is in the room with the secretary.
            "DELETE FROM envelopes WHERE room_id IN (SELECT id FROM rooms WHERE direct_key = 'secretary:' || ?)",
        ] {
            db::query(query).bind(who).execute(&mut *tx).await?;
        }
        db::query("UPDATE users SET handle = '~' || id, closed_at = ?, leaves_at = 0 WHERE id = ?").bind(now_ms()).bind(who).execute(&mut *tx).await?;
    }
    db::query("UPDATE users SET successor = ? WHERE id = ?").bind(successor).bind(id).execute(&mut *tx).await?;
    Ok((devices, bots))
}

/// Asks for the account to be deleted. Every device hears of it, and any of them can say no.
pub async fn ask_delete(Ctx(state): Ctx<State>, Me(me, device): Me) -> Api<Value> {
    only_people(&me)?;
    let mut tx = state.write().await?;
    let known: i64 = db::query_scalar("SELECT leaves_at FROM users WHERE id = ?").bind(&me.id).fetch_one(&mut *tx).await?;
    let first = known == 0;
    let at = if first { now_ms() + DELETE_WAIT } else { known };
    db::query("UPDATE users SET leaves_at = ? WHERE id = ?").bind(at).bind(&me.id).execute(&mut *tx).await?;
    still_active(&mut tx, &device).await?;
    tx.commit().await?;
    state.hub.send(&me.id, Event::Refresh);
    if first {
        push::warn(&state, &me.id, device.as_deref(), "deletion", push::DELETION);
    }
    Ok(Json(json!({ "leaves_at": at })))
}

pub async fn stay(Ctx(state): Ctx<State>, Me(me, device): Me) -> Api<Value> {
    only_people(&me)?;
    let mut tx = state.write().await?;
    db::query("UPDATE users SET leaves_at = 0 WHERE id = ?").bind(&me.id).execute(&mut *tx).await?;
    still_active(&mut tx, &device).await?;
    tx.commit().await?;
    state.hub.send(&me.id, Event::Refresh);
    Ok(Json(json!({})))
}

/// Deletes the accounts whose time has come, and what was kept for a while of those begun anew.
pub async fn close_due(state: &State) -> db::Result<()> {
    let due: Vec<String> = db::query_scalar("SELECT id FROM users WHERE leaves_at > 0 AND leaves_at <= ? AND closed_at = 0").bind(now_ms()).fetch_all(&state.db).await?;
    for id in due {
        let mut tx = state.write().await?;
        // They may have changed their mind just now.
        let still = db::query("UPDATE users SET name = '退会した人' WHERE id = ? AND leaves_at > 0 AND leaves_at <= ? AND closed_at = 0").bind(&id).bind(now_ms()).execute(&mut *tx).await?;
        if still.rows_affected() == 0 {
            continue;
        }
        let mut others = around(&mut tx, &id).await?;
        // The accounts that this one was begun anew from.
        let before: Vec<String> = db::query_scalar(
            "WITH RECURSIVE b(id) AS (SELECT id FROM users WHERE successor = ? UNION SELECT u.id FROM users u JOIN b ON u.successor = b.id) SELECT id FROM b",
        )
        .bind(&id)
        .fetch_all(&mut *tx)
        .await?;
        for old in before {
            others.extend(around(&mut tx, &old).await?);
            db::query("UPDATE users SET name = '退会した人' WHERE id = ?").bind(&old).execute(&mut *tx).await?;
            forget_for_good(&mut tx, &old).await?;
        }
        let gone = close(&mut tx, &id, None).await?;
        // Their names were chosen by this person.
        db::query("UPDATE users SET name = 'ボット' WHERE owner_id = ?").bind(&id).execute(&mut *tx).await?;
        forget_for_good(&mut tx, &id).await?;
        db::query("DELETE FROM logins WHERE user_id = ?").bind(&id).execute(&mut *tx).await?;
        tx.commit().await?;
        tell(state, &id, &gone.0, &gone.1).await?;
        for other in others {
            state.hub.send(&other, Event::Refresh);
        }
    }
    let old: Vec<String> = db::query_scalar("SELECT id FROM users WHERE closed_at > 0 AND closed_at <= ? AND id IN (SELECT user_id FROM recovery)").bind(now_ms() - KEPT_AFTER_CLOSING).fetch_all(&state.db).await?;
    for id in old {
        let mut tx = state.write().await?;
        forget_for_good(&mut tx, &id).await?;
        tx.commit().await?;
    }
    Ok(())
}

async fn forget_for_good(tx: &mut Conn, id: &str) -> db::Result<()> {
    db::query("DELETE FROM recovery WHERE user_id = ?").bind(id).execute(&mut *tx).await?;
    crate::history::erase(tx, id).await
}

#[derive(Deserialize)]
pub struct Return {
    ticket: String,
    finder: String,
    /// By the person's key, which the code opens. It lets the new number take the place of the old one.
    approval: String,
    #[serde(flatten)]
    proof: DeviceProof,
}

/// For someone who has their recovery code, but not the number any more. The device then waits like
/// any other, and goes in with the code.
pub async fn come_back(Ctx(state): Ctx<State>, Json(input): Json<Return>) -> Api<Session> {
    let device = input.proof.check(&input.ticket)?;
    let (id, name, handle, list, _) = crate::history::found(&state, &input.finder).await?;
    let mut tx = state.write().await?;
    let proved = redeem(&mut tx, &input.ticket).await?;
    // It may have been closed while this waited for its turn.
    if !db::query_scalar::<bool>("SELECT EXISTS (SELECT 1 FROM users WHERE id = ? AND closed_at = 0)").bind(&id).fetch_one(&mut *tx).await? {
        return Err(missing("このコードのアカウントは見つかりません。作り直した新しいコードがないか、確かめてください"));
    }
    if owner(&mut tx, &proved.kind, &proved.subject).await?.is_some_and(|o| o != id) {
        return Err(conflict("ほかのアカウントで使われています"));
    }
    let list = read_list(&list, &id)?;
    keys::verify_login(&list.person, &id, &input.ticket, &hex::decode(&input.approval).unwrap_or_default()).map_err(|_| forbidden("復元コードを確かめられませんでした"))?;
    if hex::decode(&device).is_none_or(|d| list.knows(&d)) {
        return Err(conflict("この端末は外されています。最初からやり直してください"));
    }
    set_login(&mut tx, &id, &proved).await?;
    let is_new = add_device(&mut tx, &id, &device, &input.proof.name(), (&proved.kind, &proved.subject)).await?;
    let token = issue_token(&mut tx, &id, Some(&device)).await?;
    tx.commit().await?;
    state.hub.send(&id, Event::Refresh);
    if is_new {
        push::warn(&state, &id, None, "device", push::DEVICE);
    }
    Ok(Json(Session { token, user: User { id, handle, name, kind: "human".into(), owner_id: None }, active: false }))
}

async fn set_login(tx: &mut Conn, id: &str, proved: &Proved) -> db::Result<()> {
    db::query("DELETE FROM logins WHERE user_id = ? AND kind = ? OR kind = ? AND subject = ?").bind(id).bind(&proved.kind).bind(&proved.kind).bind(&proved.subject).execute(&mut *tx).await?;
    db::query("INSERT INTO logins (kind, subject, user_id) VALUES (?, ?, ?)").bind(&proved.kind).bind(&proved.subject).bind(id).execute(&mut *tx).await?;
    forget_waiting(tx, id).await
}
