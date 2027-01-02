//! Calls between two people. Voice and picture go straight from one phone to the other, or through
//! a relay that cannot open them. All that happens here is passing on what the two devices have to
//! tell each other for that, sealed with a key that is in a message of their chat. It is kept nowhere.
use std::{collections::HashMap, sync::Mutex, time::Duration};

use axum::{
    extract::{Path, State as Ctx},
    http::StatusCode,
    Json,
};
use base64::{prelude::BASE64_STANDARD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    accounts::{Human, Me},
    api::{bad, forbidden, missing, Api, ApiError},
    clock, db,
    hub::Event,
    now_ms,
    operators::may_reach_others,
    switches::Part,
    State,
};

/// In base64. A description of a call with everything in it is a few kilobytes.
const LONGEST: usize = 64 << 10;
/// Each device says something every two seconds while a call begins, and more when something changes.
const SIGNALS_PER_MINUTE: u32 = 300;
const RELAYS_PER_MINUTE: u32 = 20;
/// How long whoever was given the way to the relay may use it: longer than most calls.
const RELAY_LASTS: i64 = 4 * 3600;

/// How two phones behind different routers find each other.
pub struct Calls {
    /// Tells a phone its own address on the internet. Knows nothing about the call.
    stun: Vec<String>,
    relay: Option<Relay>,
    /// What each person has asked for in the current minute.
    asked: Mutex<HashMap<(String, &'static str), (i64, u32)>>,
}

/// Cloudflare's TURN service, for the few whose networks do not let them reach each other. It costs
/// money by the gigabyte, so it is only there once somebody has set it up.
struct Relay {
    http: reqwest::Client,
    host: String,
    id: String,
    token: String,
}

impl Calls {
    /// `set`: the settings by name.
    pub fn new(set: impl Fn(&str) -> Option<String>) -> Self {
        let stun = set("STUN_URLS").unwrap_or_else(|| "stun:stun.cloudflare.com:3478".into());
        let relay = match (set("TURN_KEY_ID"), set("TURN_KEY_TOKEN")) {
            // It becomes part of an address.
            (Some(id), Some(token)) if id.bytes().all(|b| b.is_ascii_alphanumeric()) => {
                let host = set("TURN_HOST").unwrap_or_else(|| "https://rtc.live.cloudflare.com".into());
                Some(Relay { http: reqwest::Client::new(), host: host.trim_end_matches('/').into(), id, token })
            }
            (None, None) => None,
            _ => {
                tracing::warn!("calls go without a relay: it needs both TURN_KEY_ID and TURN_KEY_TOKEN");
                None
            }
        };
        Self { stun: stun.split(',').map(str::trim).filter(|u| u.starts_with("stun:")).map(str::to_owned).collect(), relay, asked: Mutex::default() }
    }

    fn count(&self, who: &str, what: &'static str, most: u32) -> Result<(), ApiError> {
        let minute = now_ms() / 60_000;
        let mut asked = self.asked.lock().unwrap();
        asked.retain(|_, (at, _)| *at == minute);
        let (_, count) = asked.entry((who.to_owned(), what)).or_insert((minute, 0));
        *count += 1;
        if *count > most { Err(ApiError(StatusCode::TOO_MANY_REQUESTS, "短い時間に操作が続いています。1分ほど待ってからお試しください")) } else { Ok(()) }
    }
}

impl Relay {
    /// A way in for one person, for a while. None if Cloudflare gives none: the call is then tried without.
    async fn open(&self) -> Option<Vec<Value>> {
        #[derive(Deserialize)]
        struct Answer {
            #[serde(rename = "iceServers")]
            servers: Vec<Value>,
        }
        let ask = self.http.post(format!("{}/v1/turn/keys/{}/credentials/generate-ice-servers", self.host, self.id)).bearer_auth(&self.token).json(&json!({ "ttl": RELAY_LASTS }));
        let answer = match clock::within(Duration::from_secs(4), ask.send()).await? {
            Ok(answer) => answer,
            Err(error) => {
                tracing::warn!(?error, "the relay for calls cannot be reached");
                return None;
            }
        };
        let status = answer.status().as_u16();
        if !(200..300).contains(&status) {
            tracing::warn!(status, "the relay for calls gives no way in");
            return None;
        }
        clock::within(Duration::from_secs(4), answer.json::<Answer>()).await?.ok().map(|a| a.servers)
    }
}

/// How a device can reach the other one. Asked for at the start of every call.
pub async fn servers(Ctx(state): Ctx<State>, Human(me): Human) -> Api<Value> {
    state.calls.count(&me.id, "relay", RELAYS_PER_MINUTE)?;
    may_reach_others(&mut *state.db.acquire().await?, &me.id).await?;
    let mut servers = vec![];
    if !state.calls.stun.is_empty() {
        servers.push(json!({ "urls": state.calls.stun }));
    }
    let relay = if state.switches.is_stopped(Part::Relay).await { None } else { state.calls.relay.as_ref() };
    if let Some(relay) = relay {
        // Its own list also has a STUN server, which is no use twice.
        let given = clock::here(relay.open()).await.unwrap_or_default();
        servers.extend(given.into_iter().filter(|s| s.get("username").is_some()));
    }
    Ok(Json(json!({ "servers": servers })))
}

/// Chosen by the caller's device.
pub fn is_id(call: &str) -> bool {
    call.len() == 32 && call.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Deserialize)]
pub struct Signal {
    /// Which call it is about, so that the device knows which key to open it with.
    call: String,
    bytes: String,
}

/// Hands something about a call to every other device of the two people. Who is not connected
/// never gets it: the devices repeat what matters.
pub async fn signal(Ctx(state): Ctx<State>, me: Me, Path(room): Path<String>, Json(new): Json<Signal>) -> Api<Value> {
    let Some(device) = me.1.as_deref().filter(|_| me.0.kind == "human") else { return Err(forbidden("この端末では使えません")) };
    if !is_id(&new.call) || new.bytes.len() > LONGEST || BASE64_STANDARD.decode(&new.bytes).is_err() {
        return Err(bad("形式が正しくありません"));
    }
    state.calls.count(&me.0.id, "signal", SIGNALS_PER_MINUTE)?;
    let people = {
        let mut db = state.db.acquire().await?;
        may_reach_others(&mut db, &me.0.id).await?;
        // The same people who may write to each other there, and nobody else.
        let other: Option<String> = db::query_scalar(
            "SELECT o.user_id FROM rooms r JOIN members m ON m.room_id = r.id AND m.user_id = ? JOIN members o ON o.room_id = r.id AND o.user_id <> m.user_id
             JOIN friends f ON f.user_id = m.user_id AND f.friend_id = o.user_id AND f.status = 'accepted' JOIN users u ON u.id = o.user_id AND u.kind = 'human'
             WHERE r.id = ? AND r.kind = 'direct'",
        )
        .bind(&me.0.id)
        .bind(&room)
        .fetch_optional(&mut *db)
        .await?;
        [other.ok_or(missing("ここでは通話できません"))?, me.0.id.clone()]
    };
    for person in people {
        state.hub.send_but(&person, Some(device), Event::Signal { room_id: room.clone(), call: new.call.clone(), bytes: new.bytes.clone() });
    }
    Ok(Json(json!({})))
}
