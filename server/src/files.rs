//! Photos that people send. Their devices seal them, so there is nothing here to look at: only
//! bytes, who left them, and in which room. The key is in the message, which is sealed as well.
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::{collections::HashMap, io, sync::Mutex, time::Duration};

use axum::{
    body::Bytes,
    extract::{Path, State as Ctx},
    http::{header, request::Parts, Method, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

use crate::{
    accounts::{still_active, Me},
    api::{bad, forbidden, missing, Api, ApiError},
    db::{query, query_as, query_scalar},
    now_ms,
    operators::may_reach_others,
    switches::Part,
    State,
};

/// `MOST` in vault/src/photos.rs fits in here with everything around it.
pub const MOST_BYTES: usize = 4 << 20;
/// Longer than for anything else: a photo may have to go over a slow line.
pub const READ_WITHIN: Duration = Duration::from_secs(90);
/// What one person may leave here in a day.
const MOST_A_DAY: i64 = 1 << 30;

pub fn is_upload(request: &Parts) -> bool {
    request.method == Method::PUT && request.uri.path().starts_with("/v1/mls/rooms/") && request.uri.path().contains("/files/")
}

/// Where the bytes lie. To keep them elsewhere, add it here: nothing else knows about it.
pub enum Files {
    /// Photos cannot be sent.
    Off,
    /// On this computer. For development, or where only one server runs and its disk stays.
    #[cfg(not(target_arch = "wasm32"))]
    Folder(PathBuf),
    /// At Cloudflare, in R2.
    #[cfg(target_arch = "wasm32")]
    Bucket(worker::send::SendWrapper<worker::Bucket>),
    /// For tests.
    Memory(Mutex<HashMap<String, Vec<u8>>>),
}

impl Files {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn folder(at: PathBuf) -> io::Result<Self> {
        std::fs::create_dir_all(&at)?;
        Ok(Self::Folder(at))
    }

    /// `name` was checked by `is_name`, or is one of painter.rs, which looks like none of these.
    pub async fn put(&self, name: &str, bytes: Bytes) -> io::Result<()> {
        match self {
            Self::Off => Err(io::ErrorKind::Unsupported.into()),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Folder(at) => {
                // Under its name only once it is complete.
                let (part, whole) = (at.join(format!("{name}.{}", uuid::Uuid::new_v4().simple())), at.join(name));
                blocking(move || {
                    let done = std::fs::write(&part, &bytes).and_then(|()| std::fs::rename(&part, whole));
                    if done.is_err() {
                        let _ = std::fs::remove_file(part);
                    }
                    done
                })
                .await
            }
            #[cfg(target_arch = "wasm32")]
            Self::Bucket(at) => crate::clock::here(async { at.put(name, bytes.to_vec()).execute().await.map(drop).map_err(at_cloudflare) }).await,
            Self::Memory(all) => {
                all.lock().unwrap().insert(name.into(), bytes.into());
                Ok(())
            }
        }
    }

    pub async fn get(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        match self {
            Self::Off => Err(io::ErrorKind::Unsupported.into()),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Folder(at) => {
                let file = at.join(name);
                blocking(move || match std::fs::read(file) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                    read => read.map(Some),
                })
                .await
            }
            #[cfg(target_arch = "wasm32")]
            Self::Bucket(at) => crate::clock::here(async {
                let Some(found) = at.get(name).execute().await.map_err(at_cloudflare)? else { return Ok(None) };
                let body = found.body().ok_or_else(|| io::Error::other("a file without its bytes"))?;
                body.bytes().await.map(Some).map_err(at_cloudflare)
            })
            .await,
            Self::Memory(all) => Ok(all.lock().unwrap().get(name).cloned()),
        }
    }

    /// Nothing to do if it is gone already.
    pub async fn remove(&self, name: &str) -> io::Result<()> {
        match self {
            Self::Off => Err(io::ErrorKind::Unsupported.into()),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Folder(at) => {
                let file = at.join(name);
                blocking(move || match std::fs::remove_file(file) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                    done => done,
                })
                .await
            }
            #[cfg(target_arch = "wasm32")]
            Self::Bucket(at) => crate::clock::here(async { at.delete(name).await.map_err(at_cloudflare) }).await,
            Self::Memory(all) => {
                all.lock().unwrap().remove(name);
                Ok(())
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> io::Result<T> + Send + 'static) -> io::Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(io::Error::other)?
}

#[cfg(target_arch = "wasm32")]
fn at_cloudflare(error: worker::Error) -> io::Error {
    io::Error::other(error.to_string())
}

/// Chosen at random by the device, so nobody can guess it.
pub fn is_name(file: &str) -> bool {
    file.len() == 32 && file.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn unkept(error: io::Error) -> ApiError {
    if error.kind() == io::ErrorKind::Unsupported {
        return ApiError(StatusCode::NOT_IMPLEMENTED, "このサーバーでは、まだ写真を使えません");
    }
    tracing::error!(%error, "files");
    ApiError(StatusCode::INTERNAL_SERVER_ERROR, "サーバーで問題が起きました")
}

/// Safe to repeat. What was left under a name never changes.
pub async fn put(Ctx(state): Ctx<State>, me: Me, Path((room, file)): Path<(String, String)>, bytes: Bytes) -> Api<Value> {
    if matches!(state.files, Files::Off) {
        return Err(unkept(io::ErrorKind::Unsupported.into()));
    }
    if !is_name(&file) || bytes.is_empty() {
        return Err(bad("写真の形式が正しくありません"));
    }
    state.switches.check(Part::Photos).await?;
    let size = bytes.len() as i64;
    let mut tx = state.write().await?;
    still_active(&mut tx, &me.1).await?;
    let kind: Option<String> = query_scalar("SELECT r.kind FROM rooms r JOIN members m ON m.room_id = r.id WHERE r.id = ? AND m.user_id = ?")
        .bind(&room)
        .bind(&me.0.id)
        .fetch_optional(&mut *tx)
        .await?;
    match kind.as_deref() {
        None => return Err(missing("トークが見つかりません")),
        // The AI is never shown any.
        Some("secretary") => return Err(forbidden("ここでは写真を送れません")),
        Some(_) => may_reach_others(&mut tx, &me.0.id).await?,
    }
    let known: Option<(String, String, i64)> = query_as("SELECT room_id, user_id, size FROM files WHERE id = ?").bind(&file).fetch_optional(&mut *tx).await?;
    if let Some(known) = known {
        if (&known.0, &known.1, known.2) != (&room, &me.0.id, size) {
            return Err(ApiError(StatusCode::CONFLICT, "この写真は、もう預かっています"));
        }
        tx.commit().await?;
        // Unless the server stopped before it had put it away.
        if state.files.get(&file).await.map_err(unkept)?.is_some() {
            return Ok(Json(json!({})));
        }
    } else {
        let today: i64 = query_scalar("SELECT COALESCE(SUM(size), 0) FROM files WHERE user_id = ? AND at > ?")
            .bind(&me.0.id)
            .bind(now_ms() - 24 * 3600 * 1000)
            .fetch_one(&mut *tx)
            .await?;
        if today + size > MOST_A_DAY {
            return Err(ApiError(StatusCode::TOO_MANY_REQUESTS, "1日に送れる写真の量を超えました。明日またお試しください"));
        }
        query("INSERT INTO files (id, room_id, user_id, size, at) VALUES (?, ?, ?, ?, ?)")
            .bind(&file)
            .bind(&room)
            .bind(&me.0.id)
            .bind(size)
            .bind(now_ms())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    state.files.put(&file, bytes).await.map_err(unkept)?;
    // The account may have ended meanwhile, and the look for its photos may have come too early for this one.
    if query_scalar::<i64>("SELECT closed_at FROM users WHERE id = ?").bind(&me.0.id).fetch_one(&state.db).await? > 0 {
        state.files.remove(&file).await.map_err(unkept)?;
        return Err(crate::accounts::denied());
    }
    Ok(Json(json!({})))
}

/// Whoever left it there took its message back. Safe to repeat. Also after they have gone from the room.
pub async fn remove(Ctx(state): Ctx<State>, me: Me, Path((room, file)): Path<(String, String)>) -> Api<Value> {
    if !is_name(&file) {
        return Err(missing("写真が見つかりません"));
    }
    let whose: Option<(String, String)> = query_as("SELECT room_id, user_id FROM files WHERE id = ?").bind(&file).fetch_optional(&state.db).await?;
    // Whether somebody else has left one there is nobody's business.
    if whose.is_none_or(|w| w != (room, me.0.id)) {
        return Ok(Json(json!({})));
    }
    // First the photo, so that none is left that nobody knows of.
    state.files.remove(&file).await.map_err(unkept)?;
    query("DELETE FROM files WHERE id = ?").bind(&file).execute(&state.db).await?;
    Ok(Json(json!({})))
}

/// Few enough for one look: at Cloudflare, each one is a request. The rest is for the next.
const MOST_AT_ONCE: i64 = 200;

/// Photos that people left who deleted their account, also under the accounts that it was begun
/// anew from. What cannot be removed now is tried again.
pub async fn remove_of_the_gone(state: &State) -> crate::db::Result<()> {
    if matches!(state.files, Files::Off) {
        return Ok(());
    }
    let theirs: Vec<String> = query_scalar(
        "WITH RECURSIVE gone(id) AS (SELECT id FROM users WHERE closed_at > 0 AND successor IS NULL
           UNION SELECT u.id FROM users u JOIN gone g ON u.successor = g.id)
         SELECT f.id FROM files f WHERE f.user_id IN (SELECT id FROM gone) LIMIT ?",
    )
    .bind(MOST_AT_ONCE)
    .fetch_all(&state.db)
    .await?;
    for file in theirs {
        // First the photo, so that none is left that nobody knows of.
        match state.files.remove(&file).await {
            Ok(()) => drop(query("DELETE FROM files WHERE id = ?").bind(&file).execute(&state.db).await?),
            Err(error) => tracing::error!(%error, "a photo of a deleted account is still there"),
        }
    }
    Ok(())
}

/// For whoever is or was in the room. Who has left cannot know the names of later ones.
pub async fn get(Ctx(state): Ctx<State>, me: Me, Path((room, file)): Path<(String, String)>) -> Result<Response, ApiError> {
    let gone = || missing("写真が見つかりません");
    let mine: bool = query_scalar(
        "SELECT EXISTS (SELECT 1 FROM files f WHERE f.id = ? AND f.room_id = ?
         AND (EXISTS (SELECT 1 FROM members m WHERE m.room_id = f.room_id AND m.user_id = ?) OR EXISTS (SELECT 1 FROM exits e WHERE e.room_id = f.room_id AND e.user_id = ?)))",
    )
    .bind(&file)
    .bind(&room)
    .bind(&me.0.id)
    .bind(&me.0.id)
    .fetch_one(&state.db)
    .await?;
    if !mine || !is_name(&file) {
        return Err(gone());
    }
    let bytes = state.files.get(&file).await.map_err(unkept)?.ok_or_else(gone)?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "private, no-store")], bytes).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_folder_gives_back_what_was_put_there() {
        let at = std::env::temp_dir().join(format!("files-{}", uuid::Uuid::new_v4().simple()));
        let files = Files::folder(at.clone()).unwrap();
        assert_eq!(files.get("a").await.unwrap(), None);
        files.put("a", Bytes::from_static(b"sealed")).await.unwrap();
        assert_eq!(files.get("a").await.unwrap().unwrap(), b"sealed");
        assert_eq!(std::fs::read_dir(&at).unwrap().count(), 1, "nothing half written is left");
        files.remove("a").await.unwrap();
        files.remove("a").await.unwrap();
        assert_eq!(files.get("a").await.unwrap(), None);
        std::fs::remove_dir_all(at).unwrap();
        assert!(files.put("b", Bytes::from_static(b"x")).await.is_err());
    }
}
