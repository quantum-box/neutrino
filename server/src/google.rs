//! What Firebase Cloud Messaging wants to hear, and what its answers mean. Nothing in here sends
//! anything, waits or looks at the clock, so it does not matter where the server runs.
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::Deserialize;
use serde_json::{json, Value};

pub const HOST: &str = "https://fcm.googleapis.com";

/// A service account that may send for one Firebase project.
pub struct Account {
    project: String,
    email: String,
    passes: String,
    key: EncodingKey,
}

impl Account {
    /// key: the text of the JSON file with its key.
    pub fn new(key: &str, now_ms: i64) -> Result<Self, Box<dyn std::error::Error>> {
        #[derive(Deserialize)]
        struct File {
            project_id: String,
            client_email: String,
            private_key: String,
            token_uri: String,
        }
        // What serde says about it could quote the key.
        let file: File = serde_json::from_str(key).map_err(|_| "this is not the key of a service account")?;
        // It becomes part of an address.
        if file.project_id.is_empty() || !file.project_id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-:.".contains(&b)) {
            return Err("the key of the service account has no good project_id".into());
        }
        let account = Self { project: file.project_id, email: file.client_email, passes: file.token_uri, key: EncodingKey::from_rsa_pem(file.private_key.as_bytes())? };
        // A key that cannot sign should stop the server now, not every ring later.
        account.ask_for_pass(now_ms)?;
        Ok(account)
    }

    /// Where a signature is changed into a pass.
    pub fn passes(&self) -> &str {
        &self.passes
    }

    /// The form to send there.
    pub fn ask_for_pass(&self, now_ms: i64) -> jsonwebtoken::errors::Result<[(&'static str, String); 2]> {
        let now = now_ms / 1000;
        let claims = json!({ "iss": self.email, "scope": "https://www.googleapis.com/auth/firebase.messaging", "aud": self.passes, "iat": now, "exp": now + 3600 });
        let signed = jsonwebtoken::encode(&Header::new(Algorithm::RS256), &claims, &self.key)?;
        Ok([("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer".into()), ("assertion", signed)])
    }

    /// Where messages go, on `HOST`.
    pub fn path(&self) -> String {
        format!("/v1/projects/{}/messages:send", self.project)
    }
}

/// Until when it is good, and the pass.
pub fn pass(status: u16, answer: &Value, now_ms: i64) -> Option<(i64, String)> {
    let pass = answer["access_token"].as_str().filter(|_| status == 200)?;
    // A little early, so that it does not run out on the way.
    Some((now_ms + (answer["expires_in"].as_i64()? - 300) * 1000, pass.to_owned()))
}

/// Only data and no notification, which Google would show as it is. `kept`: for how many seconds.
/// With a `name`, a later one takes its place.
pub fn message(id: &str, data: &Value, is_urgent: bool, kept: i64, name: Option<&str>) -> Value {
    let mut android = json!({ "priority": if is_urgent { "high" } else { "normal" }, "ttl": format!("{kept}s") });
    if let Some(name) = name {
        android["collapse_key"] = name.into();
    }
    json!({ "message": { "fid": id, "data": data, "android": android } })
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Taken,
    /// Removed from the phone, or from an app of another project.
    Gone,
    NewPass,
    /// Once more, a moment later.
    Again,
    GiveUp,
}

/// Also the word for it, which holds nothing about anybody.
pub fn verdict(status: u16, answer: &Value) -> (Verdict, String) {
    let error = &answer["error"];
    let code = error["details"].as_array().into_iter().flatten().find_map(|d| d["errorCode"].as_str()).or(error["status"].as_str()).unwrap_or_default();
    let verdict = match (status, code) {
        (200, _) => Verdict::Taken,
        (404, "UNREGISTERED") | (403, "SENDER_ID_MISMATCH") => Verdict::Gone,
        (401, _) => Verdict::NewPass,
        (500 | 503, _) => Verdict::Again,
        _ => Verdict::GiveUp,
    };
    (verdict, code.to_owned())
}
