//! Sign-in on Tachyon's pages for members. It only proves who someone is, like a phone number does:
//! what comes out is a ticket, and no token of Tachyon is kept.

use std::{sync::Mutex, time::Duration};

use axum::{
    extract::{Query, State as Ctx},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
use keys::hex;
use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{
    accounts::{hash, random, write_ticket, Human, Ticket},
    api::{bad, Api, ApiError},
    clock, db, now_ms, State,
};

const MINUTE: i64 = 60_000;
/// Tachyon gives up on a sign-in after the same time.
const SIGN_IN_LASTS: i64 = 15 * MINUTE;
/// From the browser back into the app.
const ANSWER_LASTS: i64 = 5 * MINUTE;
/// Tachyon wants a member's data gone seven days after they left. It asks for one look a day.
const LOOK_EVERY: i64 = 6 * 60 * MINUTE;
const MOST_AT_ONCE: usize = 100;

type Problem = Box<dyn std::error::Error + Send + Sync>;

pub struct Member {
    /// `https://api.n1.tachy.one/end-users/eud_...`
    issuer: String,
    client: String,
    secret: String,
    /// Registered at Tachyon, letter by letter.
    callback: String,
    known: Mutex<Option<(i64, JwkSet)>>,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
}

#[derive(Deserialize)]
struct Claims {
    sub: String,
    client_id: String,
}

impl Member {
    /// Nothing unless all of it is set up.
    pub fn from_settings(public_url: &str) -> Option<Self> {
        match ["MEMBER_ISSUER", "MEMBER_CLIENT_ID", "MEMBER_CLIENT_SECRET"].map(clock::setting) {
            [Some(issuer), Some(client), Some(secret)] => Some(Self::new(&issuer, client, secret, public_url)),
            [None, None, None] => None,
            _ => {
                tracing::warn!("sign-in at Tachyon is off: it needs MEMBER_ISSUER, MEMBER_CLIENT_ID and MEMBER_CLIENT_SECRET");
                None
            }
        }
    }

    pub fn new(issuer: &str, client: String, secret: String, public_url: &str) -> Self {
        let callback = format!("{}/callback", public_url.trim_end_matches('/'));
        Self { issuer: issuer.trim_end_matches('/').to_owned(), client, secret, callback, known: Mutex::default() }
    }

    fn page(&self, path: &str, more: &[(&str, &str)]) -> Result<String, Problem> {
        let own = [("client_id", &*self.client), ("redirect_uri", &*self.callback)];
        Ok(Url::parse_with_params(&format!("{}/{path}", self.issuer), own.iter().chain(more))?.into())
    }

    /// Any answer but 200 is an error, with its status and the word for it.
    async fn post(&self, path: &str, form: &[(&str, &str)]) -> Result<Value, Problem> {
        let own = [("client_id", &*self.client), ("client_secret", &*self.secret)];
        let form: Vec<_> = own.iter().chain(form).collect();
        let ask = async {
            let reply = reqwest::Client::new().post(format!("{}/{path}", self.issuer)).form(&form).timeout(Duration::from_secs(10)).send().await?;
            let status = reply.status();
            Ok::<_, reqwest::Error>((status, reply.text().await?))
        };
        let (status, text) = clock::here(ask).await?;
        // The answer to `revoke` is empty.
        let answer: Value = serde_json::from_str(&text).unwrap_or_default();
        if status == StatusCode::OK { Ok(answer) } else { Err(format!("{path}: {status} {}", answer["error"]).into()) }
    }

    async fn key(&self, kid: &str) -> Result<DecodingKey, Problem> {
        let (age, found) = match &*self.known.lock().unwrap() {
            Some((at, keys)) => (now_ms() - at, keys.find(kid).cloned()),
            None => (i64::MAX, None),
        };
        let found = if age > 5 * MINUTE || found.is_none() {
            let url = format!("{}/oauth2/jwks", self.issuer);
            let ask = async { reqwest::Client::new().get(url).timeout(Duration::from_secs(10)).send().await?.error_for_status()?.json().await };
            let keys: JwkSet = clock::here(ask).await?;
            let found = keys.find(kid).cloned();
            *self.known.lock().unwrap() = Some((now_ms(), keys));
            found
        } else {
            found
        };
        Ok(DecodingKey::from_jwk(&found.ok_or("unknown key")?)?)
    }

    /// One key signs for all directories, so `iss`, `aud` and `client_id` are what make it ours.
    async fn verify(&self, token: &str) -> Result<String, Problem> {
        let head = decode_header(token)?;
        if head.typ.as_deref() != Some("at+jwt") {
            return Err("not an access token of a member".into());
        }
        let mut rules = Validation::new(Algorithm::RS256);
        rules.set_audience(&[&self.client]);
        rules.set_issuer(&[&self.issuer]);
        rules.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        let claims = decode::<Claims>(token, &self.key(&head.kid.ok_or("no key id")?).await?, &rules)?.claims;
        if claims.client_id != self.client || !claims.sub.starts_with("eu_") {
            return Err("made out to someone else".into());
        }
        Ok(claims.sub)
    }

    /// `eud_.../eu_...`: a member is only somebody within their directory.
    fn subject(&self, member: &str) -> String {
        format!("{}/{member}", self.issuer.rsplit('/').next().unwrap_or_default())
    }

    /// The member behind a subject, if it is of this directory. About others Tachyon could not tell us.
    pub fn within<'a>(&self, subject: &'a str) -> Option<&'a str> {
        subject.split_once('/').filter(|(_, member)| self.subject(member) == subject).map(|(_, member)| member)
    }

    /// Those of them who left. Anything else, also an error, says nothing of the kind.
    async fn who_left(&self, members: &[&str]) -> Result<Vec<String>, Problem> {
        #[derive(Deserialize)]
        struct Status {
            withdrawn: Vec<String>,
            unknown: Vec<String>,
        }
        let status: Status = serde_json::from_value(self.post("members/status", &[("members", &members.join(" "))]).await?)?;
        if !status.unknown.is_empty() {
            tracing::error!(count = status.unknown.len(), "Tachyon does not know some members: is this the right directory?");
        }
        Ok(status.withdrawn)
    }
}

fn on(state: &State) -> Result<&Member, ApiError> {
    state.member.as_ref().ok_or(ApiError(StatusCode::SERVICE_UNAVAILABLE, "このログイン方法は、まだ使えません"))
}

// ---- signing in ----

#[derive(Deserialize)]
pub struct Start {
    /// SHA-256 of a secret that stays in the app, in hex.
    challenge: String,
}

/// Where the app sends the browser.
pub async fn start(Ctx(state): Ctx<State>, Json(input): Json<Start>) -> Api<Value> {
    let member = on(&state)?;
    if !hex::decode(&input.challenge).is_some_and(|c| c.len() == 32) {
        return Err(bad("ログインを始められませんでした"));
    }
    let (turn, verifier) = (random(), random());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
    let ask = [("response_type", "code"), ("scope", "openid"), ("state", &*turn), ("code_challenge", &*challenge), ("code_challenge_method", "S256")];
    let url = member.page("oauth2/authorize", &ask).map_err(|_| bad("ログインを始められませんでした"))?;
    db::query("DELETE FROM member_turns WHERE expires_at <= ?").bind(now_ms()).execute(&state.db).await?;
    db::query("INSERT INTO member_turns (turn, verifier, challenge, expires_at) VALUES (?, ?, ?, ?)")
        .bind(hash(&turn))
        .bind(&verifier)
        .bind(&input.challenge)
        .bind(now_ms() + SIGN_IN_LASTS)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "url": url })))
}

#[derive(Deserialize)]
pub struct Answer {
    state: Option<String>,
    iss: Option<String>,
    code: Option<String>,
    account: Option<String>,
}

/// Where Tachyon sends the browser. It goes on into the app, with nothing that is worth stealing.
pub async fn callback(Ctx(state): Ctx<State>, Query(answer): Query<Answer>) -> Response {
    // Back from the page for leaving. It says nothing about what happened there.
    let to = if answer.account.as_deref() == Some("done") {
        "account=done".to_owned()
    } else {
        match prove(&state, answer).await {
            Ok(code) => format!("code={code}"),
            Err(error) => {
                tracing::warn!(%error, "member sign-in");
                "error=failed".to_owned()
            }
        }
    };
    let headers = [(header::LOCATION, format!("musubi://member?{to}")), (header::CACHE_CONTROL, "no-store".into()), (header::REFERRER_POLICY, "no-referrer".into())];
    (StatusCode::SEE_OTHER, headers).into_response()
}

async fn prove(state: &State, answer: Answer) -> Result<String, Problem> {
    let member = state.member.as_ref().ok_or("not set up")?;
    let turn = hash(&answer.state.ok_or("no state")?);
    let mut tx = state.write().await?;
    let kept: Option<(String, String)> =
        db::query_as("SELECT verifier, challenge FROM member_turns WHERE turn = ? AND expires_at > ?").bind(&turn).bind(now_ms()).fetch_optional(&mut *tx).await?;
    // Good for one answer, whatever that is.
    db::query("DELETE FROM member_turns WHERE turn = ?").bind(&turn).execute(&mut *tx).await?;
    tx.commit().await?;
    let (verifier, challenge) = kept.ok_or("unknown or old state")?;
    if answer.iss.as_deref() != Some(&member.issuer) {
        return Err("another issuer".into());
    }
    let code = answer.code.ok_or("no code: they gave up or were refused")?;
    let form = [("grant_type", "authorization_code"), ("code", &*code), ("redirect_uri", &*member.callback), ("code_verifier", &*verifier)];
    let tokens: Tokens = serde_json::from_value(member.post("oauth2/token", &form).await?)?;
    let who = member.verify(&tokens.access_token).await;
    // From here on the server has sessions of its own. If this fails, it ends by itself in 30 days.
    if let Err(error) = member.post("oauth2/revoke", &[("token", &tokens.refresh_token)]).await {
        tracing::warn!(%error, "a session at Tachyon was left open");
    }
    let subject = member.subject(&who?);
    let code = random();
    db::query("DELETE FROM member_answers WHERE expires_at <= ?").bind(now_ms()).execute(&state.db).await?;
    db::query("INSERT INTO member_answers (code, challenge, subject, expires_at) VALUES (?, ?, ?, ?)")
        .bind(hash(&code))
        .bind(&challenge)
        .bind(&subject)
        .bind(now_ms() + ANSWER_LASTS)
        .execute(&state.db)
        .await?;
    Ok(code)
}

#[derive(Deserialize)]
pub struct Finish {
    code: String,
    /// The secret from the beginning. Whoever only saw the link into the app does not have it, and
    /// whoever only began the sign-in does not have the code.
    verifier: String,
}

pub async fn finish(Ctx(state): Ctx<State>, Json(input): Json<Finish>) -> Api<Ticket> {
    let mut tx = state.write().await?;
    let kept: Option<(String, String)> =
        db::query_as("SELECT challenge, subject FROM member_answers WHERE code = ? AND expires_at > ?").bind(hash(&input.code)).bind(now_ms()).fetch_optional(&mut *tx).await?;
    db::query("DELETE FROM member_answers WHERE code = ?").bind(hash(&input.code)).execute(&mut *tx).await?;
    tx.commit().await?;
    let subject = kept.filter(|k| k.0 == hash(&input.verifier)).ok_or(ApiError(StatusCode::GONE, "ログインを確かめられませんでした。もう一度お試しください"))?.1;
    Ok(Json(write_ticket(&state, "tachyon", &subject).await?))
}

// ---- leaving ----

/// The page on which a member leaves.
pub async fn account(Ctx(state): Ctx<State>, _: Human) -> Api<Value> {
    let url = on(&state)?.page("account", &[]).map_err(|_| bad("開けませんでした"))?;
    Ok(Json(json!({ "url": url })))
}

/// The app is back from that page. Says whether this account is over.
pub async fn recheck(Ctx(state): Ctx<State>, Human(me): Human) -> Api<Value> {
    on(&state)?;
    let own: Vec<String> = db::query_scalar("SELECT subject FROM logins WHERE kind = 'tachyon' AND user_id = ?").bind(&me.id).fetch_all(&state.db).await?;
    let left = close_those_who_left(&state, own).await.map_err(|error| {
        tracing::error!(%error, "asking Tachyon who left");
        ApiError(StatusCode::SERVICE_UNAVAILABLE, "いま確かめられません。退会は、あとで自動で反映されます")
    })?;
    Ok(Json(json!({ "left": left > 0 })))
}

async fn close_those_who_left(state: &State, subjects: Vec<String>) -> Result<usize, Problem> {
    let member = state.member.as_ref().ok_or("not set up")?;
    let members: Vec<&str> = subjects.iter().filter_map(|s| member.within(s)).collect();
    let mut count = 0;
    for some in members.chunks(MOST_AT_ONCE) {
        for left in member.who_left(some).await? {
            // No week to change their mind: at Tachyon it is final.
            db::query("UPDATE users SET leaves_at = ? WHERE closed_at = 0 AND id = (SELECT user_id FROM logins WHERE kind = 'tachyon' AND subject = ?)")
                .bind(now_ms())
                .bind(member.subject(&left))
                .execute(&state.db)
                .await?;
            count += 1;
        }
    }
    if count > 0 {
        crate::accounts::close_due(state).await?;
    }
    Ok(count)
}

/// Members also leave from other apps of the same directory, and nobody tells us. Called often,
/// looks every few hours, so that one failure is made up for on the same day.
pub async fn look_for_those_who_left(state: &State) -> Result<(), Problem> {
    if state.member.is_none() {
        return Ok(());
    }
    let last: Option<i64> = db::query_scalar("SELECT at FROM member_look").fetch_optional(&state.db).await?;
    if last.is_some_and(|at| now_ms() - at < LOOK_EVERY) {
        return Ok(());
    }
    db::query("INSERT INTO member_look (one, at) VALUES (1, ?) ON CONFLICT DO UPDATE SET at = excluded.at").bind(now_ms()).execute(&state.db).await?;
    let all: Vec<String> = db::query_scalar("SELECT subject FROM logins WHERE kind = 'tachyon'").fetch_all(&state.db).await?;
    close_those_who_left(state, all).await?;
    Ok(())
}
