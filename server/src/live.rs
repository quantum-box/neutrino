//! The connection over which a device hears at once that something is new.
use std::time::Duration;

use axum::{extract::State as Ctx, http::StatusCode, response::{IntoResponse, Response}};
use serde::Deserialize;
use tokio::sync::mpsc;

use crate::{accounts::Me, api::ApiError, clock, db, hub::Event, store::{self, User}, State};

#[cfg(not(target_arch = "wasm32"))]
#[path = "live/tcp.rs"]
mod line;
#[cfg(target_arch = "wasm32")]
#[path = "live/pair.rs"]
mod line;

use line::{Line, Upgrade};

/// The apps give up on a connection where they hear nothing for a minute.
const EVERY: Duration = Duration::from_secs(25);

pub async fn socket(Ctx(state): Ctx<State>, Me(me, device): Me, upgrade: Upgrade) -> Response {
    // Connected before answering, so that a device removed at this moment is hung up on too.
    let events = state.hub.connect(&me.id, device.as_deref());
    if !on_list(&state, &device).await {
        return ApiError(StatusCode::UNAUTHORIZED, "ログインしてください").into_response();
    }
    line::open(upgrade, move |line| serve(state, me, device, events, line))
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FromClient {
    Typing { room_id: String },
}

async fn on_list(state: &State, device: &Option<String>) -> bool {
    let found = db::query_scalar("SELECT active FROM devices WHERE key = ?").bind(device).fetch_optional(&state.db).await;
    matches!(found, Ok(Some(true)))
}

async fn serve(state: State, me: User, device: Option<String>, mut events: mpsc::Receiver<Event>, mut line: Line) {
    // Tells the client that nothing is missed from here on, so it can load now.
    let Ok(hello) = serde_json::to_string(&Event::Refresh) else { return };
    if line.say(hello).await.is_err() { return }
    // Not begun anew by what is said in between.
    let mut wait = Box::pin(clock::sleep(EVERY));
    loop {
        tokio::select! {
            event = events.recv() => {
                let Some(event) = event else { break };
                let Ok(text) = serde_json::to_string(&event) else { break };
                if line.say(text).await.is_err() { break }
            }
            () = &mut wait => {
                // Removed devices are hung up on at once. This is the second line.
                if !on_list(&state, &device).await { break }
                if line.still_here().await.is_err() { break }
                wait = Box::pin(clock::sleep(EVERY));
            }
            heard = line.hear() => {
                let Some(text) = heard else { break };
                if let Ok(FromClient::Typing { room_id }) = serde_json::from_str(&text) {
                    typing(&state, &me, room_id).await;
                }
            }
        }
    }
}

async fn typing(state: &State, me: &User, room_id: String) {
    let Ok(Some(room)) = store::room_for(&state.db, &room_id, &me.id).await else { return };
    if room.kind == "secretary" { return }
    for member in store::members(&state.db, &room_id).await.unwrap_or_default() {
        let told = room.kind == "group" || matches!(store::are_friends(&state.db, &me.id, &member.id).await, Ok(true));
        if told && member.id != me.id && member.kind == "human" {
            state.hub.send(&member.id, Event::Typing { room_id: room_id.clone(), user_id: me.id.clone() });
        }
    }
}
