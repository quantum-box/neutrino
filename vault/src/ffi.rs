//! One function for the app: a request in JSON goes in, an answer in JSON comes out.

use crate::{Error, Result, Vault, calls::{self, Calls}, photos::{self, Photo}};
use base64::{Engine, prelude::BASE64_STANDARD};
use keys::hex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, ffi::{CStr, CString, c_char}, path::Path, sync::{Arc, LazyLock, Mutex}, time::{Instant, SystemTime, UNIX_EPOCH}};
use zeroize::Zeroizing;

/// Open files, by path.
static OPEN: LazyLock<Mutex<HashMap<String, Arc<Mutex<Vault>>>>> = LazyLock::new(Mutex::default);

/// The calls of this device, and since when it counts the time for them.
static CALLS: LazyLock<(Instant, Mutex<Calls>)> = LazyLock::new(|| (Instant::now(), Mutex::default()));

#[derive(Deserialize)]
struct Ask {
    path: String,
    #[serde(flatten)]
    what: What,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum What {
    /// `broken` is a damaged file to take over from.
    Open { key: String, known: Vec<String>, next: String, broken: Option<String> },
    Close,
    /// `from`: everything from this place on, however much that is.
    Page { room: String, limit: i64, #[serde(default)] from: Option<i64> },
    /// `without`: rooms to leave out.
    Search { words: String, without: Vec<String>, limit: usize },
    KeepHome { home: String },
    Queue { id: String, room: String, body: String, at: i64, #[serde(default)] kind: String },
    Hold { id: String },
    Renew { id: String, new: String, at: i64 },
    Outgoing,
    Discard { id: String },
    Draft { room: String, text: String },
    /// Those that the person has made. Pictures are in base64.
    Stickers,
    Sticker { id: String, #[serde(default)] plain: bool },
    KeepSticker { id: String, title: String, picture: String, #[serde(default)] plain: Option<String>, at: i64 },
    DropSticker { id: String },
    /// `name`: the talk or the set.
    StickerWork { name: String },
    /// None: there is none any more.
    KeepStickerWork { name: String, #[serde(default)] text: Option<String> },
    /// These need no file. A sticker is sealed like a photo. The photo and the sealed file are in base64.
    SealPhoto { jpeg: String, w: i64, h: i64 },
    OpenPhoto { photo: Photo, sealed: String },
    /// Something happened about a call. The answer is what the app has to do, and what to show.
    Call { event: calls::Event },
}

fn bytes(text: &str) -> Result<Vec<u8>> {
    BASE64_STANDARD.decode(text).map_err(|_| Error::Talk(e2ee::Error::NotAllowed("not base64")))
}

fn answer(ask: Ask) -> Result<Value> {
    if let What::Open { key, known, next, broken } = &ask.what {
        let bytes = Zeroizing::new(hex::decode(key).unwrap_or_default());
        let key = bytes[..].try_into().map_err(|_| Error::Unreadable)?;
        // Closed first: two connections in one program would wait for each other.
        close(&ask.path);
        let (mut vault, found) = Vault::open(Path::new(&ask.path), key, known, next)?;
        if let Some(broken) = broken {
            vault.salvage(Path::new(broken), key)?;
        }
        vault.settle()?;
        let all = json!({
            "found": found, "home": vault.home()?,
            "outgoing": vault.outgoing()?, "drafts": vault.drafts()?, "plans": vault.all_plans()?, "tasks": vault.all_tasks()?, "ledger": vault.ledger()?,
        });
        OPEN.lock().unwrap_or_else(|e| e.into_inner()).insert(ask.path, Arc::new(Mutex::new(vault)));
        return Ok(all);
    }
    if let What::Close = ask.what {
        close(&ask.path);
        return Ok(json!({}));
    }
    match &ask.what {
        What::SealPhoto { jpeg, w, h } => {
            let (photo, sealed) = photos::seal(&Zeroizing::new(bytes(jpeg)?), *w, *h)?;
            return Ok(json!({ "photo": photo, "sealed": BASE64_STANDARD.encode(sealed) }));
        }
        What::OpenPhoto { photo, sealed } => return Ok(json!({ "jpeg": BASE64_STANDARD.encode(&photos::open(photo, &bytes(sealed)?)?[..]) })),
        What::Call { event } => {
            let mut calls = CALLS.1.lock().unwrap_or_else(|e| e.into_inner());
            let now = CALLS.0.elapsed().as_millis() as i64;
            let clock = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
            let acts = calls.handle(event.clone(), now, clock);
            return Ok(json!({ "acts": acts, "view": calls.view(now) }));
        }
        _ => {}
    }
    let vault = OPEN.lock().unwrap_or_else(|e| e.into_inner()).get(&ask.path).cloned().ok_or(Error::Closed)?;
    let mut vault = vault.lock().unwrap_or_else(|e| e.into_inner());
    match ask.what {
        What::Search { words, without, limit } => return Ok(json!({ "hits": vault.search(&words, &without, limit)? })),
        What::Page { room, limit, from } => {
            let (messages, more) = vault.page_from(&room, limit, from)?;
            return Ok(json!({ "messages": messages, "more": more }));
        }
        What::KeepHome { home } => vault.keep_home(&home)?,
        What::Queue { id, room, body, at, kind } => vault.queue_as(&id, &room, &kind, &body, at)?,
        What::Hold { id } => vault.hold(&id)?,
        What::Renew { id, new, at } => vault.renew(&id, &new, at)?,
        What::Outgoing => {
            vault.settle()?;
            return Ok(json!({ "outgoing": vault.outgoing()? }));
        }
        What::Discard { id } => vault.discard(&id)?,
        What::Stickers => return Ok(json!({ "stickers": vault.stickers()? })),
        What::Sticker { id, plain } => return Ok(json!({ "picture": vault.sticker(&id, plain)?.map(|p| BASE64_STANDARD.encode(&p[..])) })),
        What::KeepSticker { id, title, picture, plain, at } => vault.keep_sticker(&id, &title, &bytes(&picture)?, plain.as_deref().map(bytes).transpose()?.as_deref(), at)?,
        What::DropSticker { id } => vault.drop_sticker(&id)?,
        What::StickerWork { name } => return Ok(json!({ "text": vault.sticker_work(&name)? })),
        What::KeepStickerWork { name, text } => vault.keep_sticker_work(&name, text.as_deref())?,
        What::Draft { room, text } => vault.draft(&room, &text)?,
        What::Open { .. } | What::Close | What::SealPhoto { .. } | What::OpenPhoto { .. } | What::Call { .. } => unreachable!("handled above"),
    }
    Ok(json!({}))
}

fn close(path: &str) {
    crate::talk::forget(path);
    let gone = OPEN.lock().unwrap_or_else(|e| e.into_inner()).remove(path);
    // Waits for whoever is still using it.
    if let Some(vault) = gone {
        drop(vault.lock());
    }
}

pub fn call(request: &str) -> String {
    match serde_json::from_str(request).map_err(Error::from).and_then(answer) {
        Ok(v) => v,
        Err(e) => {
            let word = match e {
                Error::Unreadable => "unreadable",
                Error::Newer => "newer",
                Error::Closed => "closed",
                _ => "storage",
            };
            json!({ "error": word, "text": e.to_string() })
        }
    }
    .to_string()
}

/// # Safety
/// `request` must be a valid C string. The answer must be given to `keys_free` once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vault_call(request: *const c_char) -> *mut c_char {
    let request = unsafe { CStr::from_ptr(request) }.to_str().unwrap_or_default();
    CString::new(call(request)).map_or(std::ptr::null_mut(), CString::into_raw)
}
