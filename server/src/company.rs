//! How those who answer reports come in with their account at the company: Tachyon's own sign-in,
//! not the one for members. It only says who someone is. Who may come in is in `OPERATORS`.

use std::time::Duration;

use axum::{
    extract::{Query, State as Ctx},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{
    accounts::{hash, random},
    clock, db, now_ms,
    operators::{begin, cookie, page, Oops},
    invites::escape,
    State,
};

const SIGN_IN_LASTS: i64 = 10 * 60_000;

type Problem = Box<dyn std::error::Error + Send + Sync>;

pub struct Company {
    /// `https://api.n1.tachy.one`
    issuer: String,
    client: String,
    secret: String,
    /// Where the operators' pages are, without a trailing slash.
    desk: String,
    /// Names, and whose they are at Tachyon.
    operators: Vec<(String, String)>,
}

impl Company {
    /// Nothing unless all of it is set up.
    pub fn from_settings() -> Option<Self> {
        let names = ["DESK_URL", "COMPANY_ISSUER", "COMPANY_CLIENT_ID", "COMPANY_CLIENT_SECRET"];
        match names.map(clock::setting) {
            [Some(desk), Some(issuer), Some(client), Some(secret)] => Some(Self::new(&desk, &issuer, client, secret, &clock::setting("OPERATORS").unwrap_or_default())),
            _ => None,
        }
    }

    /// `operators`: `佐藤=us_..., 鈴木=us_...`
    pub fn new(desk: &str, issuer: &str, client: String, secret: String, operators: &str) -> Self {
        let operators = operators
            .split(',')
            .filter_map(|one| one.split_once('='))
            .map(|(name, id)| (name.trim().to_owned(), id.trim().to_owned()))
            .filter(|(name, id)| !name.is_empty() && !id.is_empty())
            .collect();
        Self { issuer: issuer.trim_end_matches('/').to_owned(), client, secret, desk: desk.trim_end_matches('/').to_owned(), operators }
    }

    pub fn lets_in(&self, name: &str) -> bool {
        self.operators.iter().any(|(known, _)| known == name)
    }

    fn callback(&self) -> String {
        format!("{}/callback", self.desk)
    }

    fn is_secure(&self) -> bool {
        self.desk.starts_with("https:")
    }

    /// Whose code this is. Asked of Tachyon itself, over TLS, so there is no signature to check.
    async fn who(&self, code: &str, verifier: &str) -> Result<String, Problem> {
        #[derive(Deserialize)]
        struct Tokens {
            access_token: String,
            refresh_token: Option<String>,
        }
        let http = reqwest::Client::new();
        let wait = Duration::from_secs(10);
        let callback = self.callback();
        let form = [
            ("grant_type", "authorization_code"),
            ("client_id", &self.client),
            ("client_secret", &self.secret),
            ("code", code),
            ("redirect_uri", &callback),
            ("code_verifier", verifier),
        ];
        let ask = async { http.post(format!("{}/oauth2/token", self.issuer)).form(&form).timeout(wait).send().await?.error_for_status()?.json::<Tokens>().await };
        let tokens = clock::here(ask).await?;
        let ask = async { http.get(format!("{}/oauth2/userinfo", self.issuer)).bearer_auth(&tokens.access_token).timeout(wait).send().await?.error_for_status()?.json::<Value>().await };
        let person = clock::here(ask).await;
        // From here on there is a session of our own.
        if let Some(token) = tokens.refresh_token {
            let end = json!({ "token": token, "client_id": self.client, "client_secret": self.secret });
            let ask = async { http.post(format!("{}/oauth2/revoke", self.issuer)).json(&end).timeout(wait).send().await?.error_for_status() };
            if let Err(error) = clock::here(ask).await {
                tracing::warn!(%error, "a session of an operator at Tachyon was left open");
            }
        }
        Ok(person?["sub"].as_str().filter(|sub| !sub.is_empty()).ok_or("nobody")?.to_owned())
    }
}

const OFF: Oops = Oops::Said(StatusCode::NOT_FOUND, "会社のログインは、まだ使えません");

/// A link leads here, no form: the page for signing in is at another address.
pub async fn start(Ctx(state): Ctx<State>) -> Result<Response, Oops> {
    let company = state.company.as_ref().ok_or(OFF)?;
    let (turn, verifier) = (random(), random());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
    let callback = company.callback();
    let ask = [
        ("response_type", "code"),
        ("client_id", &*company.client),
        ("redirect_uri", &*callback),
        ("scope", "openid"),
        ("state", &*turn),
        ("code_challenge", &*challenge),
        ("code_challenge_method", "S256"),
    ];
    let url = Url::parse_with_params(&format!("{}/oauth2/authorize", company.issuer), ask).map_err(|_| OFF)?;
    db::query("DELETE FROM desk_turns WHERE expires_at <= ?").bind(now_ms()).execute(&state.db).await?;
    db::query("INSERT INTO desk_turns (turn, verifier, expires_at) VALUES (?, ?, ?)")
        .bind(hash(&turn))
        .bind(&verifier)
        .bind(now_ms() + SIGN_IN_LASTS)
        .execute(&state.db)
        .await?;
    // Only the browser that began may end it. Lax, as it comes back from another site.
    let mine = cookie("turn", &turn, "Lax", SIGN_IN_LASTS, company.is_secure());
    Ok(([(header::SET_COOKIE, mine)], Redirect::to(url.as_str())).into_response())
}

#[derive(Deserialize)]
pub struct Answer {
    state: Option<String>,
    code: Option<String>,
}

pub async fn callback(Ctx(state): Ctx<State>, headers: HeaderMap, Query(answer): Query<Answer>) -> Result<Response, Oops> {
    let company = state.company.as_ref().ok_or(OFF)?;
    let failed = || Oops::Said(StatusCode::FORBIDDEN, "ログインを確かめられませんでした。もう一度お試しください");
    let turn = answer.state.filter(|turn| crate::operators::read_cookie(&headers, "turn") == Some(turn)).ok_or_else(failed)?;
    let mut tx = state.write().await?;
    let verifier: Option<String> =
        db::query_scalar("SELECT verifier FROM desk_turns WHERE turn = ? AND expires_at > ?").bind(hash(&turn)).bind(now_ms()).fetch_optional(&mut *tx).await?;
    db::query("DELETE FROM desk_turns WHERE turn = ?").bind(hash(&turn)).execute(&mut *tx).await?;
    tx.commit().await?;
    let (verifier, code) = verifier.zip(answer.code).ok_or_else(failed)?;
    let id = company.who(&code, &verifier).await.map_err(|error| {
        tracing::warn!(%error, "an operator's sign-in");
        failed()
    })?;
    let Some((name, _)) = company.operators.iter().find(|(_, known)| *known == id) else {
        // Shown to them, so that they can ask to be let in.
        let text = format!("<h1>このアカウントでは入れません</h1><p>入れるようにするには、次の番号を設定に加えてください。</p><p><strong>{}</strong></p><p><a href=\"/login\">ログインへ戻る</a></p>", escape(&id));
        return Ok((StatusCode::FORBIDDEN, page("ログイン", None, &text)).into_response());
    };
    let session = begin(&state, name).await?;
    // Not a redirect: that would still count as coming from the other site, without the new cookie.
    let on = Html("<!DOCTYPE html><html lang=\"ja\"><head><meta charset=\"utf-8\"><title>ログイン</title><meta http-equiv=\"refresh\" content=\"0;url=/\"></head><body><a href=\"/\">通報の一覧へ</a></body></html>");
    Ok(([(header::SET_COOKIE, cookie("operator", &session, "Strict", crate::operators::SESSION_LASTS, company.is_secure()))], on).into_response())
}
