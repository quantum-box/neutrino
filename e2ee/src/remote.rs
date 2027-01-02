//! The real delivery service, as a device sees it. How a request travels is up to the app.

use crate::{Error, Result, identity::DeviceList, server::{Envelope, Outgoing, Posted, Service}};
use base64::{Engine, prelude::BASE64_STANDARD};
use keys::hex;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap};

/// Sends one request as the signed-in device: method, path and JSON. Answers with the status, or
/// 0 without a connection, and the JSON.
pub trait Wire {
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value);
}

/// Lets only questions through. For the notification extension, which must not change anything.
pub struct GetOnly<W>(pub W);

impl<W: Wire> Wire for GetOnly<W> {
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        if method == "GET" { self.0.call(method, path, body) } else { (0, Value::Null) }
    }
}

/// Answers of the last `look`. Each is used once at most: whoever asks again wants news.
#[derive(Default)]
struct Look {
    newest: HashMap<String, i64>,
    infos: HashMap<String, Option<i64>>,
    welcomes: Option<Vec<(i64, String, i64, Vec<u8>)>>,
    packages: Option<Vec<i64>>,
    closed: Vec<String>,
}

pub struct Remote<W> {
    wire: W,
    look: RefCell<Look>,
}

fn odd() -> Error {
    Error::Server(200, "an answer that makes no sense".into())
}

fn bytes(v: &Value) -> Result<Vec<u8>> {
    BASE64_STANDARD.decode(v.as_str().ok_or_else(odd)?).map_err(|_| odd())
}

fn text(b: &[u8]) -> String {
    BASE64_STANDARD.encode(b)
}

fn number(v: &Value) -> Result<i64> {
    v.as_i64().ok_or_else(odd)
}

fn all<'a, T>(v: &'a Value, each: impl Fn(&'a Value) -> Result<T>) -> Result<Vec<T>> {
    v.as_array().ok_or_else(odd)?.iter().map(each).collect()
}

/// Names from outside end up in paths, so they must not be able to change them.
fn safe(name: &str) -> Result<&str> {
    let ok = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok { Ok(name) } else { Err(Error::NotAllowed("a name that cannot be asked for")) }
}

impl<W: Wire> Remote<W> {
    pub fn new(wire: W) -> Self {
        Self { wire, look: RefCell::default() }
    }

    pub fn wire(&self) -> &W {
        &self.wire
    }

    fn ask(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        match self.wire.call(method, path, body) {
            (200, answer) => Ok(answer),
            (status, answer) => Err(Error::Server(status, answer["error"].as_str().unwrap_or("no answer").into())),
        }
    }

    /// Asks where everything stands. Call it before `Device::sync`, which then only asks about
    /// rooms with something new. Without it, `sync` works too, one request per room.
    pub fn look(&self) -> Result<()> {
        let v = self.ask("GET", "/v1/mls/look", None)?;
        let mut look = Look::default();
        for (room, r) in v["rooms"].as_object().ok_or_else(odd)? {
            look.newest.insert(room.clone(), number(&r["n"])?);
            look.infos.insert(room.clone(), r["info_epoch"].as_i64());
        }
        look.welcomes = Some(welcomes(&v)?);
        look.packages = Some(all(&v["packages"], number)?);
        look.closed = all(&v["closed"], |c| Ok(c.as_str().ok_or_else(odd)?.into()))?;
        self.look.replace(look);
        Ok(())
    }

    /// Accounts in this person's rooms that are over, as the server says after a `look`.
    pub fn closed(&self) -> Vec<String> {
        self.look.borrow().closed.clone()
    }

    /// For what is not about rooms.
    pub fn request(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        self.ask(method, path, body)
    }

    /// The rooms this person is in, as the server says after a `look`.
    pub fn rooms(&self) -> Vec<String> {
        self.look.borrow().newest.keys().cloned().collect()
    }

    fn facts(&self, room: &str) -> Result<Option<(i64, Option<Vec<u8>>)>> {
        match self.ask("GET", &format!("/v1/mls/rooms/{}/info", safe(room)?), None) {
            Err(Error::Server(404, _)) => Ok(None),
            v => {
                let v = v?;
                Ok(Some((number(&v["epoch"])?, Some(&v["info"]).filter(|i| !i.is_null()).map(bytes).transpose()?)))
            }
        }
    }
}

fn welcomes(v: &Value) -> Result<Vec<(i64, String, i64, Vec<u8>)>> {
    all(&v["welcomes"], |w| Ok((number(&w["id"])?, w["room"].as_str().ok_or_else(odd)?.into(), number(&w["n"])?, bytes(&w["bytes"])?)))
}

impl<W: Wire> Service for Remote<W> {
    fn put_list(&mut self, list: &DeviceList) -> Result<bool> {
        match self.ask("PUT", "/v1/keys/list", Some(json!({ "list": serde_json::to_string(list)? }))) {
            Err(Error::Server(409, _)) => Ok(false),
            v => v.map(|_| true),
        }
    }

    fn list(&self, account: &str) -> Result<Option<DeviceList>> {
        let v = match self.ask("GET", &format!("/v1/mls/people/{}/list", safe(account)?), None) {
            Err(Error::Server(404, _)) => return Ok(None),
            v => v?,
        };
        Ok(v["list"].as_str().map(serde_json::from_str).transpose()?)
    }

    fn put_package(&self, _: &str, _: &[u8], bytes: &[u8], expires: i64) -> Result<()> {
        self.ask("POST", "/v1/mls/packages", Some(json!({ "bytes": text(bytes), "expires": expires }))).map(|_| ())
    }

    fn take_package(&self, device: &[u8]) -> Result<Option<Vec<u8>>> {
        match self.ask("POST", &format!("/v1/mls/devices/{}/package", hex::encode(device)), None) {
            Err(Error::Server(404, _)) => Ok(None),
            v => Some(&v?["bytes"]).filter(|b| !b.is_null()).map(bytes).transpose(),
        }
    }

    fn packages_left(&self, _: &[u8], until: i64) -> Result<usize> {
        let known = self.look.borrow_mut().packages.take();
        let all = match known {
            Some(p) => p,
            None => all(&self.ask("GET", "/v1/mls/look", None)?["packages"], number)?,
        };
        Ok(all.into_iter().filter(|e| *e > until).count())
    }

    fn create_room(&mut self, room: &str, _: &str, _: &[u8]) -> Result<bool> {
        self.ask("POST", &format!("/v1/mls/rooms/{}", safe(room)?), None)?["ours"].as_bool().ok_or_else(odd)
    }

    fn post(&mut self, o: &Outgoing<'_>) -> Result<Posted> {
        let body = json!({
            "id": o.id, "bytes": text(o.bytes), "people": o.people, "notify": o.notify, "call": o.call, "info": o.info.map(text),
            "devices": o.welcome.map_or(vec![], |(d, _)| d.iter().map(|d| hex::encode(d)).collect()), "welcome": o.welcome.map(|(_, w)| text(w)),
        });
        let v = self.ask("POST", &format!("/v1/mls/rooms/{}/envelopes", safe(o.room)?), Some(body))?;
        match v["result"].as_str() {
            Some("accepted") => Ok(Posted::Accepted(number(&v["n"])?)),
            Some("stale") => Ok(Posted::Stale),
            Some("refused") => Ok(Posted::Refused),
            _ => Err(odd()),
        }
    }

    fn after(&self, room: &str, seq: i64) -> Result<Vec<Envelope>> {
        if self.look.borrow_mut().newest.remove(room).is_some_and(|n| n <= seq) {
            return Ok(vec![]);
        }
        let v = self.ask("GET", &format!("/v1/mls/rooms/{}/envelopes?after={seq}", safe(room)?), None)?;
        all(&v, |e| Ok(Envelope { seq: number(&e["n"])?, id: e["id"].as_str().ok_or_else(odd)?.into(), bytes: bytes(&e["bytes"])?, at: number(&e["at"])?, sender: e["sender"].as_str().unwrap_or_default().into(), notify: e["notify"] == true }))
    }

    fn welcomes(&self, _: &[u8]) -> Result<Vec<(i64, String, i64, Vec<u8>)>> {
        let known = self.look.borrow_mut().welcomes.take();
        known.map_or_else(|| welcomes(&self.ask("GET", "/v1/mls/look", None)?), Ok)
    }

    fn drop_welcome(&self, id: i64) -> Result<()> {
        self.ask("DELETE", &format!("/v1/mls/welcomes/{id}"), None).map(|_| ())
    }

    fn epoch(&self, room: &str) -> Result<Option<i64>> {
        Ok(self.facts(room)?.map(|f| f.0))
    }

    fn put_info(&self, room: &str, _: &str, _: &[u8], epoch: i64, info: &[u8]) -> Result<()> {
        self.ask("PUT", &format!("/v1/mls/rooms/{}/info", safe(room)?), Some(json!({ "epoch": epoch, "info": text(info) }))).map(|_| ())
    }

    fn info_epoch(&self, room: &str) -> Result<Option<i64>> {
        let known = self.look.borrow_mut().infos.remove(room);
        known.map_or_else(|| Ok(self.facts(room)?.and_then(|(epoch, info)| info.map(|_| epoch))), Ok)
    }

    fn info(&self, room: &str) -> Result<Option<(i64, Vec<u8>)>> {
        Ok(self.facts(room)?.and_then(|(epoch, info)| Some((epoch, info?))))
    }
}
