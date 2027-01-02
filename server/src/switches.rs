//! Parts that the company can stop at once, without a new version: with feature flags of Tachyon.
//! A flag that is on stops something, so nothing stops when there is no flag, or Tachyon does not answer.
//! Chats themselves cannot be stopped here. Tachyon learns nothing about who asks for what.
use std::{sync::Mutex, time::Duration};

use axum::http::StatusCode;
use serde_json::json;

use crate::{api::ApiError, clock, gateway::Gateway, now_ms};

/// How old what the flags said may get.
const FRESH: i64 = 60_000;
/// Somebody is waiting for it.
const LONGEST: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Signup,
    Bots,
    Photos,
    Stickers,
    Secretary,
    /// Calls go on without it, but not between all networks.
    Relay,
}

impl Part {
    pub const ALL: [Self; 6] = [Self::Signup, Self::Bots, Self::Photos, Self::Stickers, Self::Secretary, Self::Relay];

    pub fn flag(self) -> &'static str {
        match self {
            Self::Signup => "feature.neutrino.stop-signup",
            Self::Bots => "feature.neutrino.stop-bots",
            Self::Photos => "feature.neutrino.stop-photos",
            Self::Stickers => "feature.neutrino.stop-stickers",
            Self::Secretary => "feature.neutrino.stop-secretary",
            Self::Relay => "feature.neutrino.stop-relay",
        }
    }

    fn words(self) -> &'static str {
        match self {
            Self::Signup => "新しい登録を、一時的に止めています。しばらくしてから、もう一度お試しください",
            Self::Bots => "ボットの追加を、一時的に止めています。しばらくしてから、もう一度お試しください",
            Self::Photos => "写真の送信を、一時的に止めています。しばらくしてから、もう一度お試しください",
            Self::Stickers => "スタンプの作成を、一時的に止めています。しばらくしてから、もう一度お試しください",
            Self::Secretary => "AI の機能を、一時的に止めています。しばらくしてから、もう一度お試しください",
            Self::Relay => "通話の中継を、一時的に止めています",
        }
    }
}

pub struct Switches {
    gateway: Option<Gateway>,
    last: Mutex<Last>,
}

#[derive(Default)]
struct Last {
    asked_at: i64,
    stopped: Vec<Part>,
}

impl Switches {
    /// `set`: the settings by name.
    pub fn new(set: impl Fn(&str) -> Option<String>) -> Self {
        Self { gateway: Gateway::new(set, "TACHYON_API_KEY"), last: Mutex::default() }
    }

    pub async fn is_stopped(&self, part: Part) -> bool {
        self.look(now_ms()).await;
        self.last.lock().unwrap().stopped.contains(&part)
    }

    pub async fn check(&self, part: Part) -> Result<(), ApiError> {
        if self.is_stopped(part).await { Err(ApiError(StatusCode::SERVICE_UNAVAILABLE, part.words())) } else { Ok(()) }
    }

    /// For tests: as if what the flags said were old.
    pub fn grow_old(&self) {
        self.last.lock().unwrap().asked_at = 0;
    }

    async fn look(&self, now: i64) {
        let Some(gateway) = &self.gateway else { return };
        {
            // Whoever comes in the meantime goes by what was said before, and does not ask too.
            let mut last = self.last.lock().unwrap();
            if now - last.asked_at < FRESH {
                return;
            }
            last.asked_at = now;
        }
        let body = json!({ "keys": Part::ALL.map(Part::flag) });
        let said = match clock::here(clock::within(LONGEST, gateway.post("/v1/feature-flags/values", &body))).await {
            Some(Ok(said)) => said,
            // What was stopped stays stopped.
            Some(Err(trouble)) => return tracing::warn!(%trouble, "the switches cannot be read"),
            None => return tracing::warn!("the switches cannot be read: took too long"),
        };
        let Some(values) = said["values"].as_array() else { return tracing::warn!("the switches cannot be read: no values") };
        let is_on = |part: &Part| values.iter().any(|v| v["key"] == part.flag() && v["enabled"] == true);
        let stopped: Vec<_> = Part::ALL.into_iter().filter(is_on).collect();
        let before = std::mem::replace(&mut self.last.lock().unwrap().stopped, stopped.clone());
        if before != stopped {
            tracing::warn!(?stopped, "the switches have changed");
        }
    }
}
