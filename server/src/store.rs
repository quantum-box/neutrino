//! Queries shared by the parts of the HTTP API.
use serde::Serialize;
use crate::db::{self, from_row, Conn, Db, Executor};
use uuid::Uuid;

use crate::{hub::Event, now_ms, State};

#[derive(Clone, Debug, Serialize)]
pub struct User {
    pub id: String,
    pub handle: String,
    pub name: String,
    pub kind: String,
    #[serde(skip)]
    pub owner_id: Option<String>,
}
from_row!(User { id, handle, name, kind, owner_id });

#[derive(Clone, Debug, Serialize)]
pub struct Room {
    pub id: String,
    pub kind: String,
    pub title: String,
}
from_row!(Room { id, kind, title });

pub async fn members(db: impl Executor, room_id: &str) -> db::Result<Vec<User>> {
    db::query_as(
        "SELECT u.id, u.handle, u.name, u.kind, u.owner_id FROM users u
         JOIN members m ON m.user_id = u.id WHERE m.room_id = ? ORDER BY u.name",
    )
    .bind(room_id)
    .fetch_all(db)
    .await
}

/// The room, but only if the user is in it.
pub async fn room_for(db: &Db, room_id: &str, user_id: &str) -> db::Result<Option<Room>> {
    db::query_as(
        "SELECT r.id, r.kind, r.title FROM rooms r JOIN members m ON m.room_id = r.id
         WHERE r.id = ? AND m.user_id = ?",
    )
    .bind(room_id)
    .bind(user_id)
    .fetch_optional(db)
    .await
}

pub async fn are_friends(db: &Db, a: &str, b: &str) -> db::Result<bool> {
    let found: Option<i64> = db::query_scalar(
        "SELECT 1 FROM friends WHERE user_id = ? AND friend_id = ? AND status = 'accepted'",
    )
    .bind(a)
    .bind(b)
    .fetch_optional(db)
    .await?;
    Ok(found.is_some())
}

pub async fn mark_read(state: &State, room_id: &str, user_id: &str, device: Option<&str>, seq: i64) -> db::Result<()> {
    let latest: Option<i64> = db::query_scalar("SELECT MAX(n) FROM envelopes WHERE room_id = ?")
        .bind(room_id)
        .fetch_one(&state.db)
        .await?;
    let seq = seq.min(latest.unwrap_or(0));
    let changed = db::query("UPDATE members SET last_read = ? WHERE room_id = ? AND user_id = ? AND last_read < ?")
        .bind(seq)
        .bind(room_id)
        .bind(user_id)
        .bind(seq)
        .execute(&state.db)
        .await?
        .rows_affected();
    if changed > 0 {
        crate::push::read_elsewhere(state, user_id, device, room_id);
        for member in members(&state.db, room_id).await? {
            state.hub.send(
                &member.id,
                Event::Read { room_id: room_id.into(), user_id: user_id.into(), seq },
            );
        }
    }
    Ok(())
}

/// Inside a transaction, so that a room never exists without its members.
pub async fn create_room(
    tx: &mut Conn,
    kind: &str,
    title: &str,
    direct_key: Option<&str>,
    user_ids: &[&str],
) -> db::Result<Room> {
    let id = Uuid::new_v4().to_string();
    let created = db::query(
        "INSERT OR IGNORE INTO rooms (id, kind, title, direct_key, created_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(kind)
    .bind(title)
    .bind(direct_key)
    .bind(now_ms())
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if created == 0 {
        return db::query_as("SELECT id, kind, title FROM rooms WHERE direct_key = ?")
            .bind(direct_key)
            .fetch_one(&mut *tx)
            .await;
    }
    for user_id in user_ids {
        db::query("INSERT OR IGNORE INTO members (room_id, user_id) VALUES (?, ?)")
            .bind(&id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
    }
    Ok(Room { id, kind: kind.into(), title: title.into() })
}

/// The room where a person's devices keep what they ask the AI and what it says. Nobody else is ever
/// in there, and it is sealed like any other. Made once.
pub async fn desk(tx: &mut Conn, user: &str) -> db::Result<()> {
    let key = format!("secretary:{user}");
    // No dash, which would say that it is between two people.
    let id = Uuid::new_v4().simple().to_string();
    let made = db::query("INSERT OR IGNORE INTO rooms (id, kind, direct_key, created_at) VALUES (?, 'secretary', ?, ?)").bind(&id).bind(&key).bind(now_ms()).execute(&mut *tx).await?;
    if made.rows_affected() == 1 {
        db::query("INSERT INTO members (room_id, user_id) VALUES (?, ?)").bind(&id).bind(user).execute(&mut *tx).await?;
    }
    Ok(())
}
