//! Checks the identity token from "Sign in with Apple".

use std::{sync::Mutex, time::Duration};

use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
use serde::Deserialize;

use crate::{clock, now_ms};

const KEYS: &str = "https://appleid.apple.com/auth/keys";

pub struct Apple {
    /// The app's bundle id, which the token must be made out to.
    audience: String,
    /// Fixed keys are for tests. Otherwise Apple's are fetched and kept for a while.
    fixed: bool,
    known: Mutex<Option<(i64, JwkSet)>>,
}

#[derive(Deserialize)]
pub struct Claims {
    pub sub: String,
    pub nonce: String,
}

type Problem = Box<dyn std::error::Error + Send + Sync>;

impl Apple {
    pub fn new(audience: String) -> Self {
        Self { audience, fixed: false, known: Mutex::default() }
    }

    pub fn with_keys(audience: String, keys: JwkSet) -> Self {
        Self { audience, fixed: true, known: Mutex::new(Some((now_ms(), keys))) }
    }

    async fn key(&self, kid: &str) -> Result<DecodingKey, Problem> {
        let (age, found) = match &*self.known.lock().unwrap() {
            Some((at, keys)) => (now_ms() - at, keys.find(kid).cloned()),
            None => (i64::MAX, None),
        };
        // An unknown key may be a new one, but strangers must not make us ask Apple all the time.
        let refetch = !self.fixed && (age > 24 * 3_600_000 || (found.is_none() && age > 60_000));
        let found = if refetch {
            let ask = async { reqwest::Client::new().get(KEYS).timeout(Duration::from_secs(10)).send().await?.error_for_status()?.json().await };
            let keys: JwkSet = clock::here(ask).await?;
            let found = keys.find(kid).cloned();
            *self.known.lock().unwrap() = Some((now_ms(), keys));
            found
        } else {
            found
        };
        Ok(DecodingKey::from_jwk(&found.ok_or("unknown key")?)?)
    }

    pub async fn verify(&self, token: &str) -> Result<Claims, Problem> {
        let kid = decode_header(token)?.kid.ok_or("no key id")?;
        let mut rules = Validation::new(Algorithm::RS256);
        rules.set_audience(&[&self.audience]);
        rules.set_issuer(&["https://appleid.apple.com"]);
        rules.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        Ok(decode::<Claims>(token, &self.key(&kid).await?, &rules)?.claims)
    }
}
