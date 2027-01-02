//! Rings the phones of people whose app is closed. Apple and Google get a sealed note of always the
//! same size, which only the phone can open. It says which place in which room this is about,
//! because even that would show them who is in a room together. Apple also gets a fixed text to show
//! when that fails. On Android the app itself puts every notification together, that text included.
//! An iPhone hears of a call in a way of its own, PushKit: only that wakes a closed app, which then
//! has to ring at once. So Apple learns that it is a call, but not whose.
use std::{collections::HashMap, io::Write, path::PathBuf, sync::Mutex, time::Duration};

use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit};
use axum::{
    extract::{Path, State as Ctx},
    Json,
};
use base64::{prelude::BASE64_STANDARD, Engine};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use keys::hex;
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use crate::db::{self, from_row, Conn};

use crate::{
    accounts::{still_active, Me},
    api::{bad, forbidden, Api},
    google::{self, Account, Verdict},
    clock, now_ms, State,
};

/// Longer than any note can be.
const NOTE: usize = 200;
/// Apple wants a new one at least every 60 minutes, and at most every 20.
const TOKEN_LASTS: i64 = 40 * 60 * 1000;
/// After this a ring is of no use any more. The message itself is not affected.
const KEPT: i64 = 7 * 24 * 3600;
/// The same for a call, in seconds. Nobody rings for much longer.
const CALLS_KEPT: i64 = 30;
const CALL: &str = "voip";

pub const RESTART: &str = "アカウントをはじめ直す申し込みがありました。心当たりがなければ、アプリを開いて止めてください。";
pub const DEVICE: &str = "新しい端末がログインを待っています。心当たりがなければ、許可しないでください。";
pub const DELETION: &str = "アカウントの削除が予定されました。心当たりがなければ、アプリを開いて取り消してください。";
/// For operators.
pub const REPORT: &str = "通報が届きました。運営画面で内容を確かめてください。";

/// An Android phone has these two itself.
const MADE: &str = "スタンプができました。押すと見られます。";
const UNMADE: &str = "スタンプを描けませんでした。押すと、もう一度試せます。";

/// How rings reach phones.
pub enum Way {
    Off,
    /// Development only: one line of JSON each, for the Simulator.
    File(PathBuf),
    /// Tests only.
    Memory(Mutex<Vec<Sent>>),
    /// Whoever uses the other kind of phone is not rung if one of them is missing.
    Real { apple: Option<Apns>, google: Option<Fcm> },
}

/// Who reaches a phone.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    #[default]
    Apple,
    Google,
}

impl Service {
    fn name(self) -> &'static str {
        match self {
            Self::Apple => "apple",
            Self::Google => "google",
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Sent {
    pub service: Service,
    pub token: String,
    /// `alert`, `background` for what nobody sees, or `voip` for a call.
    pub kind: &'static str,
    pub payload: Value,
}

pub struct Push {
    pub way: Way,
    /// Someone who is looking at a device right now gets this long to read it there.
    pub wait: Duration,
    /// A phone that was told of a call gets this long to connect. Otherwise it is off or out of reach,
    /// and hears of the call as of any message, once it is back.
    pub wait_for_call: Duration,
    /// Up to where each device was rung by this server, by room. Lost with a restart, and then a
    /// notification stays until the app is opened.
    rung: Mutex<HashMap<String, HashMap<String, i64>>>,
}

impl Push {
    pub fn new(way: Way) -> Self {
        Self { way, wait: Duration::from_secs(3), wait_for_call: Duration::from_secs(15), rung: Mutex::default() }
    }

    fn is_off(&self) -> bool {
        matches!(self.way, Way::Off)
    }
}

struct Phone {
    device: String,
    service: String,
    token: String,
    key: String,
    /// Where it wants to hear of calls.
    calls: Option<String>,
}
from_row!(Phone { device, service, token, key, calls });
/// Of the devices `d` that may be rung.
const PHONES: &str = "SELECT p.device, p.service, p.token, p.key, c.token AS calls FROM pushes p JOIN devices d ON d.key = p.device AND d.active = 1 LEFT JOIN call_pushes c ON c.device = p.device";

impl Phone {
    fn service(&self) -> Service {
        if self.service == Service::Google.name() { Service::Google } else { Service::Apple }
    }
}

// ---- for the app ----

#[derive(Deserialize)]
pub struct Registration {
    /// From Apple a token, from Google the number of the app's installation.
    token: String,
    #[serde(default)]
    service: Service,
    /// Made by the device, to open its notes with.
    key: String,
    /// Apple's other token, for calls.
    calls: Option<String>,
}

/// Where this device is reached, sent at every start. Whoever used the phone before is not rung on it any more.
pub async fn register(Ctx(state): Ctx<State>, Me(me, device): Me, Json(new): Json<Registration>) -> Api<Value> {
    let Some(device) = device.filter(|_| me.kind == "human") else { return Err(forbidden("この端末では使えません")) };
    // Apple's becomes part of an address.
    let is_token = |token: &str| (8..=512).contains(&token.len()) && token.bytes().all(|b| match new.service {
        Service::Apple => b.is_ascii_hexdigit(),
        Service::Google => b.is_ascii_alphanumeric() || b"-_:".contains(&b),
    });
    let is_good = is_token(&new.token) && new.calls.as_ref().is_none_or(|c| new.service == Service::Apple && is_token(c));
    if !is_good || hex::decode(&new.key).is_none_or(|k| k.len() != 32) {
        return Err(bad("通知の設定が正しくありません"));
    }
    let token = if new.service == Service::Apple { new.token.to_ascii_lowercase() } else { new.token };
    let mut tx = state.write().await?;
    db::query("DELETE FROM pushes WHERE token = ? OR device = ?").bind(&token).bind(&device).execute(&mut *tx).await?;
    db::query("INSERT INTO pushes (device, service, token, key, at) VALUES (?, ?, ?, ?, ?)").bind(&device).bind(new.service.name()).bind(&token).bind(&new.key).bind(now_ms()).execute(&mut *tx).await?;
    let calls = new.calls.map(|c| c.to_ascii_lowercase());
    db::query("DELETE FROM call_pushes WHERE token = ? OR device = ?").bind(&calls).bind(&device).execute(&mut *tx).await?;
    if let Some(calls) = calls {
        db::query("INSERT INTO call_pushes (device, token, at) VALUES (?, ?, ?)").bind(&device).bind(&calls).bind(now_ms()).execute(&mut *tx).await?;
    }
    still_active(&mut tx, &Some(device)).await?;
    tx.commit().await?;
    Ok(Json(json!({})))
}

pub async fn unregister(Ctx(state): Ctx<State>, Me(_, device): Me) -> Api<Value> {
    let Some(device) = device else { return Ok(Json(json!({}))) };
    let mut tx = state.write().await?;
    forget(&mut tx, &device).await?;
    tx.commit().await?;
    Ok(Json(json!({})))
}

/// For the person, on all their devices. Only here can a ring be kept back: a phone shows whatever arrives.
pub async fn mute(Ctx(state): Ctx<State>, Me(me, _): Me, Path(room): Path<String>) -> Api<Value> {
    crate::api::my_room(&state, &room, &me).await?;
    db::query("INSERT OR IGNORE INTO muted (user_id, room_id) VALUES (?, ?)").bind(&me.id).bind(&room).execute(&state.db).await?;
    state.hub.send(&me.id, crate::hub::Event::Refresh);
    Ok(Json(json!({})))
}

pub async fn unmute(Ctx(state): Ctx<State>, Me(me, _): Me, Path(room): Path<String>) -> Api<Value> {
    db::query("DELETE FROM muted WHERE user_id = ? AND room_id = ?").bind(&me.id).bind(&room).execute(&state.db).await?;
    state.hub.send(&me.id, crate::hub::Event::Refresh);
    Ok(Json(json!({})))
}

pub async fn forget(tx: &mut Conn, device: &str) -> db::Result<()> {
    db::query("DELETE FROM pushes WHERE device = ?").bind(device).execute(&mut *tx).await?;
    db::query("DELETE FROM call_pushes WHERE device = ?").bind(device).execute(&mut *tx).await.map(|_| ())
}

// ---- what rings ----

/// `m`: only the phone can read it. What Apple and Google see has the same length each time.
fn seal(key: &str, note: Value) -> Option<String> {
    let cipher = Aes256Gcm::new_from_slice(&hex::decode(key)?).ok()?;
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let note = format!("{:<NOTE$}", note.to_string());
    let sealed = cipher.encrypt(&nonce.into(), note.as_bytes()).ok()?;
    Some(BASE64_STANDARD.encode([&nonce[..], &sealed].concat()))
}

/// What the app's icon shows: everything unread, except where the person wants no notice.
async fn total(state: &State, user: &str) -> db::Result<i64> {
    db::query_scalar(
        "SELECT COUNT(*) FROM envelopes e JOIN members m ON m.room_id = e.room_id JOIN users u ON u.id = m.user_id
         WHERE m.user_id = ? AND e.notify = 1 AND e.sender_id <> ? AND e.n > m.last_read AND e.created_at > u.restarted_at
         AND NOT EXISTS (SELECT 1 FROM muted WHERE user_id = ? AND room_id = e.room_id)",
    )
    .bind(user)
    .bind(user)
    .bind(user)
    .fetch_one(&state.db)
    .await
}

/// Something new at place `n` of a room, for everybody but the sender. Never holds up the sender.
/// `call`: somebody calls, and this is the number of the call.
pub fn ring(state: &State, room: &str, n: i64, sender: &str, call: Option<String>) {
    if state.push.is_off() {
        return;
    }
    let (state, room, sender) = (state.clone(), room.to_owned(), sender.to_owned());
    state.clone().tasks.spawn(async move {
        let people: db::Result<Vec<String>> = db::query_scalar("SELECT user_id FROM members WHERE room_id = ? AND user_id <> ?").bind(&room).bind(&sender).fetch_all(&state.db).await;
        for user in people.unwrap_or_else(failed) {
            let (state, room, call) = (state.clone(), room.clone(), call.clone());
            state.clone().tasks.spawn(async move {
                let told = match &call {
                    Some(call) => ring_calls(&state, &room, n, &user, call).await.unwrap_or_else(failed),
                    None => vec![],
                };
                // A connection does not prove that anybody is looking, so this only waits.
                if state.hub.is_connected(&user) {
                    clock::sleep(state.push.wait).await;
                }
                if let Err(error) = ring_one(&state, &room, n, &user, &|d| !told.iter().any(|t| t == d), None).await {
                    tracing::error!(%error, "ringing");
                }
                if told.is_empty() {
                    return;
                }
                clock::sleep(state.push.wait_for_call).await;
                let is_lost = |d: &str| told.iter().any(|t| t == d) && !state.hub.is_device_connected(&user, d);
                if let Err(error) = ring_one(&state, &room, n, &user, &is_lost, call.as_deref()).await {
                    tracing::error!(%error, "ringing");
                }
            });
        }
    });
}

fn failed<T>(error: db::Error) -> Vec<T> {
    tracing::error!(%error, "ringing");
    vec![]
}

/// The phones of a person who has not read up to there and wants to hear of it.
async fn phones_for(state: &State, room: &str, n: i64, user: &str) -> db::Result<Vec<Phone>> {
    db::query_as(&format!(
        "{PHONES} JOIN members m ON m.user_id = d.user_id AND m.room_id = ? AND m.last_read < ?
         WHERE d.user_id = ? AND NOT EXISTS (SELECT 1 FROM muted WHERE user_id = ? AND room_id = ?)"
    ))
    .bind(room)
    .bind(n)
    .bind(user)
    .bind(user)
    .bind(room)
    .fetch_all(&state.db)
    .await
}

/// Lets iPhones ring for a call, also those that are connected: the app may be asleep all the same,
/// and it knows a call that it has heard of already. Says which devices were told.
async fn ring_calls(state: &State, room: &str, n: i64, user: &str, call: &str) -> db::Result<Vec<String>> {
    let mut told = vec![];
    let phones = phones_for(state, room, n, user).await?;
    if phones.iter().all(|p| p.calls.is_none()) {
        return Ok(told);
    }
    let unread = total(state, user).await?;
    for mut phone in phones {
        let Some(token) = phone.calls.take() else { continue };
        let Some(note) = seal(&phone.key, json!({ "kind": "call", "room": room, "n": n, "unread": unread, "call": call })) else { continue };
        told.push(phone.device.clone());
        send(state, Phone { token, ..phone }, CALL, json!({ "m": note }), None);
    }
    Ok(told)
}

/// `name`: lets the app put something better in its place.
async fn ring_one(state: &State, room: &str, n: i64, user: &str, is_meant: &(impl Fn(&str) -> bool + Sync), name: Option<&str>) -> db::Result<()> {
    let mut phones = phones_for(state, room, n, user).await?;
    phones.retain(|p| is_meant(&p.device));
    if phones.is_empty() {
        return Ok(());
    }
    let unread = total(state, user).await?;
    for phone in phones {
        let Some(note) = seal(&phone.key, json!({ "kind": "message", "room": room, "n": n, "unread": unread })) else { continue };
        {
            let mut rung = state.push.rung.lock().unwrap();
            let last = rung.entry(phone.device.clone()).or_default().entry(room.into()).or_default();
            *last = n.max(*last);
        }
        let payload = match phone.service() {
            Service::Apple => json!({ "aps": { "alert": { "body": "新しいメッセージ" }, "sound": "default", "mutable-content": 1 }, "m": note }),
            Service::Google => json!({ "m": note }),
        };
        send(state, phone, "alert", payload, name);
    }
    Ok(())
}

/// A room was read to its end on one device: the notices about it can go from the others. Apple
/// and Google may drop this, and then they go when the app is opened.
pub fn read_elsewhere(state: &State, user: &str, device: Option<&str>, room: &str) {
    if state.push.is_off() {
        return;
    }
    let (state, user, device, room) = (state.clone(), user.to_owned(), device.map(str::to_owned), room.to_owned());
    state.clone().tasks.spawn(async move {
        let work = async {
            let unread = crate::envelopes::unread(&state, &room, &user).await?;
            if unread > 0 {
                return Ok(());
            }
            let phones: Vec<Phone> = db::query_as(&format!("{PHONES} WHERE d.user_id = ?")).bind(&user).fetch_all(&state.db).await?;
            let all = total(&state, &user).await?;
            for phone in phones {
                let was = state.push.rung.lock().unwrap().get_mut(&phone.device).and_then(|r| r.remove(&room));
                let Some(n) = was.filter(|_| device.as_ref() != Some(&phone.device)) else { continue };
                let Some(note) = seal(&phone.key, json!({ "kind": "read", "room": room, "n": n, "unread": all })) else { continue };
                let payload = match phone.service() {
                    Service::Apple => json!({ "aps": { "content-available": 1 }, "m": note }),
                    Service::Google => json!({ "m": note }),
                };
                send(&state, phone, "background", payload, None);
            }
            Ok::<_, db::Error>(())
        };
        if let Err(error) = work.await {
            tracing::error!(%error, "ringing");
        }
    });
}

/// Something that the owner of an account must hear of, on every device but the one that did it.
/// `text` is all there is to know, also for Apple. An Android phone has these texts itself. `name` lets a later one take its place.
pub fn warn(state: &State, user: &str, except: Option<&str>, name: &'static str, text: &'static str) {
    if state.push.is_off() {
        return;
    }
    let (state, user, except) = (state.clone(), user.to_owned(), except.map(str::to_owned));
    state.clone().tasks.spawn(async move {
        let phones: db::Result<Vec<Phone>> =
            db::query_as(&format!("{PHONES} WHERE d.user_id = ? AND d.key IS NOT ?"))
                .bind(&user)
                .bind(&except)
                .fetch_all(&state.db)
                .await;
        for phone in phones.unwrap_or_else(failed) {
            let payload = match phone.service() {
                Service::Apple => json!({ "aps": { "alert": { "body": text }, "sound": "default" }, "warning": name }),
                Service::Google => json!({ "warning": name }),
            };
            send(&state, phone, "alert", payload, Some(name));
        }
    });
}

/// Whether a ring has a way to this device.
pub async fn reaches(state: &State, device: &Option<String>) -> db::Result<bool> {
    let service: Option<String> = db::query_scalar("SELECT service FROM pushes WHERE device = ?").bind(device).fetch_optional(&state.db).await?;
    Ok(match &state.push.way {
        Way::Off => false,
        Way::File(_) | Way::Memory(_) => service.is_some(),
        Way::Real { apple, google } => service.is_some_and(|s| if s == Service::Google.name() { google.is_some() } else { apple.is_some() }),
    })
}

/// The stickers that this device asked for are there, `made` of them. Unless it has fetched them by then.
/// Apple and Google see that there are some, but not what is on them.
pub fn stickers(state: &State, device: &str, set: &str, made: i64) {
    if state.push.is_off() {
        return;
    }
    let (state, device, set) = (state.clone(), device.to_owned(), set.to_owned());
    state.clone().tasks.spawn(async move {
        clock::sleep(state.push.wait).await;
        let phone: db::Result<Option<Phone>> =
            db::query_as(&format!("{PHONES} WHERE p.device = ? AND EXISTS (SELECT 1 FROM sets WHERE id = ?)")).bind(&device).bind(&set).fetch_optional(&state.db).await;
        let phone = match phone {
            Ok(Some(phone)) => phone,
            Ok(None) => return,
            Err(error) => return tracing::error!(%error, "ringing"),
        };
        let payload = match phone.service() {
            Service::Apple => json!({ "aps": { "alert": { "body": if made > 0 { MADE } else { UNMADE } }, "sound": "default" }, "stickers": set }),
            Service::Google => json!({ "stickers": set, "made": made.to_string() }),
        };
        send(&state, phone, "alert", payload, None);
    });
}

fn send(state: &State, phone: Phone, kind: &'static str, payload: Value, name: Option<&str>) {
    let sent = Sent { service: phone.service(), token: phone.token, kind, payload };
    match &state.push.way {
        Way::Off => {}
        Way::Memory(all) => all.lock().unwrap().push(sent),
        Way::File(path) => {
            let line = serde_json::to_string(&sent).unwrap_or_default() + "\n";
            let written = std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut f| f.write_all(line.as_bytes()));
            if let Err(error) = written {
                tracing::error!(%error, "the file for notifications");
            }
        }
        Way::Real { .. } => {
            let (state, name) = (state.clone(), name.map(str::to_owned));
            state.clone().tasks.spawn(async move {
                let name = name.as_deref();
                let Way::Real { apple, google } = &state.push.way else { return };
                let gone = match (sent.service, apple, google) {
                    (Service::Apple, Some(apns), _) => clock::here(apns.deliver(&sent, name)).await,
                    (Service::Google, _, Some(fcm)) => clock::here(fcm.deliver(&sent, name)).await,
                    _ => None,
                };
                // Registered after that moment, it is a good one again.
                let Some(gone) = gone else { return };
                let done = db::query(if sent.kind == CALL { "DELETE FROM call_pushes WHERE token = ? AND at <= ?" } else { "DELETE FROM pushes WHERE token = ? AND at <= ?" }).bind(&sent.token).bind(gone).execute(&state.db).await;
                if let Err(error) = done {
                    tracing::error!(%error, "forgetting a token");
                }
            });
        }
    }
}

const LONGEST: Duration = Duration::from_secs(5);

/// The way there is up to Cloudflare, and always encrypted: `host` is a fixed one.
#[cfg(target_arch = "wasm32")]
fn client(_host: &str) -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder().build()
}

/// Without TLS only for a stand-in on this computer, where nothing would settle on HTTP/2.
#[cfg(not(target_arch = "wasm32"))]
fn client(host: &str) -> reqwest::Result<reqwest::Client> {
    let http = reqwest::Client::builder().timeout(LONGEST);
    if host.starts_with("http://127.0.0.1:") { http.http2_prior_knowledge() } else { http.https_only(true) }.build()
}

// ---- Apple ----

pub struct Apns {
    http: reqwest::Client,
    host: String,
    /// The app's bundle id.
    topic: String,
    key_id: String,
    team_id: String,
    key: EncodingKey,
    signed: Mutex<Option<(i64, String)>>,
}

impl Apns {
    /// key: the text of the .p8 file.
    pub fn new(host: &str, topic: &str, key_id: &str, team_id: &str, key: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let apns = Self {
            http: client(host)?, host: host.trim_end_matches('/').into(), topic: topic.into(), key_id: key_id.into(), team_id: team_id.into(),
            key: EncodingKey::from_ec_pem(key.as_bytes())?, signed: Mutex::default(),
        };
        // A key that cannot sign should stop the server now, not every ring later.
        apns.sign(false)?;
        Ok(apns)
    }

    /// `set`: the settings by name. The app and its team are the same as for signing in and for links.
    pub fn from_settings(key: &str, set: impl Fn(&str) -> Option<String>) -> Result<Self, Box<dyn std::error::Error>> {
        let need = |name: &str, or: &str| set(name).or_else(|| set(or)).ok_or(format!("the key for notifications also needs {name}"));
        let host = set("APNS_HOST").unwrap_or_else(|| "https://api.sandbox.push.apple.com".into());
        Self::new(&host, &need("APNS_TOPIC", "APPLE_BUNDLE_ID")?, &need("APNS_KEY_ID", "")?, &need("APNS_TEAM_ID", "APPLE_TEAM_ID")?, key)
    }

    fn sign(&self, anew: bool) -> jsonwebtoken::errors::Result<String> {
        let mut signed = self.signed.lock().unwrap();
        if let Some((_, token)) = signed.as_ref().filter(|(at, _)| !anew && now_ms() - at < TOKEN_LASTS) {
            return Ok(token.clone());
        }
        let header = Header { kid: Some(self.key_id.clone()), ..Header::new(Algorithm::ES256) };
        let token = jsonwebtoken::encode(&header, &json!({ "iss": self.team_id, "iat": now_ms() / 1000 }), &self.key)?;
        *signed = Some((now_ms(), token.clone()));
        Ok(token)
    }

    /// If the token is of no use any more: since when. Anything else is given up on after one more
    /// try at most, because a late ring helps nobody.
    async fn deliver(&self, sent: &Sent, name: Option<&str>) -> Option<i64> {
        #[derive(Deserialize, Default)]
        struct Answer {
            #[serde(default)]
            reason: String,
            timestamp: Option<i64>,
        }
        let is_call = sent.kind == CALL;
        let topic = if is_call { format!("{}.voip", self.topic) } else { self.topic.clone() };
        let mut anew = false;
        for _ in 0..2 {
            let started = now_ms();
            let mut request = self
                .http
                .post(format!("{}/3/device/{}", self.host, sent.token))
                .header("authorization", format!("bearer {}", self.sign(anew).ok()?))
                .header("apns-topic", &topic)
                .header("apns-push-type", sent.kind)
                .header("apns-priority", if sent.kind == "background" { "5" } else { "10" })
                .header("apns-expiration", now_ms() / 1000 + if is_call { CALLS_KEPT } else { KEPT });
            if let Some(name) = name {
                request = request.header("apns-collapse-id", name);
            }
            let answer = match request.json(&sent.payload).timeout(LONGEST).send().await {
                Ok(answer) => answer,
                Err(error) => {
                    // Its address holds the token, which has no place in a log.
                    let error = error.without_url();
                    tracing::warn!(?error, "Apple's notification service cannot be reached");
                    continue;
                }
            };
            let status = answer.status().as_u16();
            if status == 200 {
                return None;
            }
            let answer: Answer = answer.json().await.unwrap_or_default();
            tracing::warn!(status, reason = answer.reason, "a notification was not taken");
            match (status, answer.reason.as_str()) {
                (410, _) => return Some(answer.timestamp.unwrap_or(started)),
                (400, "BadDeviceToken" | "DeviceTokenNotForTopic") => return Some(started),
                (403, "ExpiredProviderToken") => anew = true,
                _ => return None,
            }
        }
        None
    }
}

// ---- Google ----

/// Firebase Cloud Messaging. What to say to Google and what its answers mean is in google.rs, which
/// knows nothing about how requests get there.
pub struct Fcm {
    http: reqwest::Client,
    host: String,
    account: Account,
    /// Until when it is good, and the pass. Held while a new one is fetched, so that only one is.
    pass: tokio::sync::Mutex<Option<(i64, String)>>,
}

impl Fcm {
    /// key: the text of the JSON file with a service account's key.
    pub fn new(host: &str, key: &str) -> Result<Self, Box<dyn std::error::Error>> {
        Ok(Self { http: client(host)?, host: host.trim_end_matches('/').into(), account: Account::new(key, now_ms())?, pass: Default::default() })
    }

    /// `refused`: the one that Google does not take any more.
    async fn pass(&self, refused: Option<&str>) -> Option<String> {
        let mut pass = self.pass.lock().await;
        if let Some((_, good)) = pass.as_ref().filter(|(until, pass)| now_ms() < *until && Some(pass.as_str()) != refused) {
            return Some(good.clone());
        }
        let form = self.account.ask_for_pass(now_ms()).ok()?;
        let answer = match self.http.post(self.account.passes()).form(&form).timeout(LONGEST).send().await {
            Ok(answer) => answer,
            Err(error) => {
                tracing::warn!(?error, "Google's sign-in cannot be reached");
                return None;
            }
        };
        let status = answer.status().as_u16();
        let Some(new) = google::pass(status, &answer.json().await.unwrap_or_default(), now_ms()) else {
            tracing::warn!(status, "Google does not accept the key of the service account");
            return None;
        };
        *pass = Some(new.clone());
        Some(new.1)
    }

    /// As for Apple: since when the address is of no use, if it is not.
    async fn deliver(&self, sent: &Sent, name: Option<&str>) -> Option<i64> {
        let to = format!("{}{}", self.host, self.account.path());
        let message = google::message(&sent.token, &sent.payload, sent.kind == "alert", KEPT, name);
        let mut refused: Option<String> = None;
        for _ in 0..2 {
            let started = now_ms();
            let pass = self.pass(refused.as_deref()).await?;
            let answer = match self.http.post(&to).bearer_auth(&pass).json(&message).timeout(LONGEST).send().await {
                Ok(answer) => answer,
                Err(error) => {
                    tracing::warn!(?error, "Google's notification service cannot be reached");
                    continue;
                }
            };
            let status = answer.status().as_u16();
            let (verdict, code) = google::verdict(status, &answer.json().await.unwrap_or_default());
            if verdict != Verdict::Taken {
                // Its text may quote the address, which has no place in a log.
                tracing::warn!(status, code, "a notification was not taken");
            }
            match verdict {
                Verdict::Taken | Verdict::GiveUp => return None,
                Verdict::Gone => return Some(started),
                Verdict::NewPass => refused = Some(pass),
                Verdict::Again => clock::sleep(Duration::from_secs(1)).await,
            }
        }
        None
    }
}
