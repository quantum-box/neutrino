//! Tachyon's model gateway: every AI that the server asks is asked through it, and it puts the cost on one tenant.
use serde_json::Value;

pub struct Gateway {
    http: reqwest::Client,
    host: String,
    key: String,
    /// Whose money it is.
    tenant: String,
}

/// For the log: only the kind of trouble, never what was asked.
pub enum Trouble {
    Unreachable,
    CutOff(u16),
    /// What it says may name what was asked. Not for the log.
    Said(u16, String),
    NoJson,
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable => f.write_str("cannot be reached"),
            Self::CutOff(status) => write!(f, "cut off, {status}"),
            Self::Said(status, _) => write!(f, "{status}"),
            Self::NoJson => f.write_str("no JSON"),
        }
    }
}

impl Gateway {
    /// `set`: the settings by name. `key`: the name of the one with the key. Each key may do only one thing.
    pub fn new(set: impl Fn(&str) -> Option<String>, key: &str) -> Option<Self> {
        Some(Self {
            key: set(key)?,
            tenant: set("TACHYON_TENANT_ID")?,
            host: set("TACHYON_HOST").unwrap_or_else(|| "https://api.n1.tachy.one".into()).trim_end_matches('/').into(),
            http: reqwest::Client::new(),
        })
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value, Trouble> {
        let ask = self.http.post(format!("{}{path}", self.host)).bearer_auth(&self.key).header("x-operator-id", &self.tenant).json(body);
        let answer = ask.send().await.map_err(|_| Trouble::Unreachable)?;
        let status = answer.status().as_u16();
        let said = answer.text().await.map_err(|_| Trouble::CutOff(status))?;
        if status != 200 {
            return Err(Trouble::Said(status, said));
        }
        serde_json::from_str(&said).map_err(|_| Trouble::NoJson)
    }
}
