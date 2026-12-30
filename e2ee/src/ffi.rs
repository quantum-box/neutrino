//! The smallest bridge to Swift: open, sync, read. Text in and out is UTF-8.

use crate::{Error, Result, device::{Device, Message}, server::Server};
use std::{ffi::{CStr, CString, c_char}, path::Path, ptr};

/// The only friend in the trial.
const FRIEND: &str = "花子";

unsafe fn text<'a>(p: *const c_char) -> &'a str {
    unsafe { CStr::from_ptr(p) }.to_str().unwrap_or_default()
}

fn open(file: &str, server: &str, account: &str) -> Result<Device> {
    let (file, server) = (Path::new(file), || Server::open(Path::new(server)));
    if !account.is_empty() && (!file.exists() || !Device::open(file, server()?)?.is_set_up()?) {
        // The real app puts the owner's key into the recovery package. This trial has none.
        let (mut d, _) = Device::first(file, server()?, account)?;
        d.befriend(FRIEND)?;
        d.finish_setup()?;
    }
    Device::open(file, server()?)
}

/// What the room holds now. A problem never hides the messages.
fn show(d: &Device, room: &str, problem: Option<Error>) -> Result<(Vec<Message>, i64, usize, Option<Error>)> {
    Ok((d.messages(room)?, d.waiting(room)?, d.unsent(room)?.len(), problem))
}

fn answer(r: Result<(Vec<Message>, i64, usize, Option<Error>)>) -> *mut c_char {
    let json = match r {
        Ok((m, waiting, held, problem)) => serde_json::json!({ "waiting": waiting, "held": held, "problem": problem.map(|p| p.to_string()), "messages": m.iter().map(|m| serde_json::json!({ "id": m.id, "from": m.from, "text": m.text })).collect::<Vec<_>>() }),
        Err(e) => serde_json::json!({ "error": e.to_string() }),
    };
    CString::new(json.to_string()).map_or(ptr::null_mut(), CString::into_raw)
}

/// Opens the device file (making the device first if `account` is given), fetches everything new
/// and returns the room's messages as JSON. Nothing stays open or in memory afterwards.
/// # Safety
/// All four must be valid C strings. The answer must be given to `e2ee_free` once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e2ee_sync(file: *const c_char, server: *const c_char, account: *const c_char, room: *const c_char) -> *mut c_char {
    let (file, server, account, room) = unsafe { (text(file), text(server), text(account), text(room)) };
    answer((|| {
        let mut d = open(file, server, account)?;
        let problem = d.sync().err();
        show(&d, room, problem)
    })())
}

/// Stores the message and tries to send it. An error means it was not stored; otherwise never send
/// it again: `waiting` counts what will leave later, with `e2ee_flush`, and `held` what the
/// person has to decide about.
/// # Safety
/// As for `e2ee_sync`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e2ee_send(file: *const c_char, server: *const c_char, room: *const c_char, message: *const c_char) -> *mut c_char {
    let (file, server, room, message) = unsafe { (text(file), text(server), text(room), text(message)) };
    answer((|| {
        let mut d = open(file, server, "")?;
        let problem = d.send(room, message)?.waiting;
        show(&d, room, problem)
    })())
}

/// Sends what is still waiting.
/// # Safety
/// As for `e2ee_sync`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e2ee_flush(file: *const c_char, server: *const c_char, room: *const c_char) -> *mut c_char {
    let (file, server, room) = unsafe { (text(file), text(server), text(room)) };
    answer((|| {
        let mut d = open(file, server, "")?;
        let problem = d.flush(room).err();
        show(&d, room, problem)
    })())
}

/// # Safety
/// `p` must come from this library and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e2ee_free(p: *mut c_char) {
    if !p.is_null() {
        drop(unsafe { CString::from_raw(p) });
    }
}
