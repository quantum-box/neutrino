//! Checks the identity tokens from "Sign in with Apple" and "Sign in with Google".

use std::{sync::Mutex, time::Duration};

use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
use serde::Deserialize;

use crate::{clock, now_ms};

/// Whose accounts these are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Apple,
    Google,
}

impl Who {
    /// Also the kind of login in the database.
    pub fn name(self) -> &'static str {
        match self {
            Self::Apple => "apple",
            Self::Google => "google",
        }
    }
    fn keys(self) -> &'static str {
        match self {
            Self::Apple => "https://appleid.apple.com/auth/keys",
            Self::Google => "https://www.googleapis.com/oauth2/v3/certs",
        }
    }
    fn issuers(self) -> &'static [&'static str] {
        match self {
            Self::Apple => &["https://appleid.apple.com"],
            Self::Google => &["https://accounts.google.com", "accounts.google.com"],
        }
    }
}

pub struct Signer {
    pub who: Who,
    /// Whom the token must be made out to: the app's bundle id at Apple, the server's client id at Google.
    pub audience: String,
    /// Fixed keys are for tests. Otherwise theirs are fetched and kept for a while.
    fixed: bool,
    known: Mutex<Option<(i64, JwkSet)>>,
}

#[derive(Deserialize)]
pub struct Claims {
    pub sub: String,
    pub nonce: String,
}

type Problem = Box<dyn std::error::Error + Send + Sync>;

impl Signer {
    /// Those that are set up.
    pub fn all(set: impl Fn(&str) -> Option<String>) -> Vec<Self> {
        let named = [(Who::Apple, "APPLE_BUNDLE_ID"), (Who::Google, "GOOGLE_CLIENT_ID")];
        named.into_iter().filter_map(|(who, name)| Some(Self::new(who, set(name)?))).collect()
    }

    pub fn new(who: Who, audience: String) -> Self {
        Self { who, audience, fixed: false, known: Mutex::default() }
    }

    pub fn with_keys(who: Who, audience: String, keys: JwkSet) -> Self {
        Self { who, audience, fixed: true, known: Mutex::new(Some((now_ms(), keys))) }
    }

    async fn key(&self, kid: &str) -> Result<DecodingKey, Problem> {
        let (age, found) = match &*self.known.lock().unwrap() {
            Some((at, keys)) => (now_ms() - at, keys.find(kid).cloned()),
            None => (i64::MAX, None),
        };
        // An unknown key may be a new one, but strangers must not make us ask all the time.
        let refetch = !self.fixed && (age > 24 * 3_600_000 || (found.is_none() && age > 60_000));
        let found = if refetch {
            let ask = async { reqwest::Client::new().get(self.who.keys()).timeout(Duration::from_secs(10)).send().await?.error_for_status()?.json().await };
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
        rules.set_issuer(self.who.issuers());
        rules.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        Ok(decode::<Claims>(token, &self.key(&kid).await?, &rules)?.claims)
    }
}
