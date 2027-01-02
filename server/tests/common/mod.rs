#![allow(dead_code)]
use std::{collections::HashMap, future::IntoFuture, sync::Mutex};

use chat_server::{app, Company, Files, Member, Push, Secretary, Signer, Sms, State, Way};
use reqwest::Method;
use serde_json::{json, Value};

pub struct Server {
    pub base: String,
    pub http: reqwest::Client,
    pub state: State,
    /// With its own database.
    pub dir: tempfile::TempDir,
}

#[derive(Clone)]
pub struct Person {
    pub id: String,
    pub token: String,
    pub phone: String,
    /// The device's key, its public half, my list as this device knows it, and the way back.
    pub secret: Value,
    pub key: Value,
    pub mine: Value,
    pub recovery: Value,
}

/// What the app does with the shared key library.
pub fn keys_ask(request: Value) -> Value {
    serde_json::from_str(&keys::ffi::call(&request.to_string())).unwrap()
}

/// `a` with the fields of `b` as well.
pub fn plus(mut a: Value, b: Value) -> Value {
    a.as_object_mut().unwrap().extend(b.as_object().unwrap().clone());
    a
}

impl Server {
    pub async fn start(ai: Option<Secretary>) -> Self {
        Self::with(ai, None).await
    }
    pub async fn with(ai: Option<Secretary>, signer: Option<Signer>) -> Self {
        Self::ringing(ai, signer, Way::Memory(Mutex::default())).await
    }
    /// Where people sign in as members of Tachyon, or nowhere.
    pub async fn member(member: Option<Member>) -> Self {
        Self::all(None, None, Way::Memory(Mutex::default()), |state| match member {
            Some(member) => state.with_member(member),
            None => state,
        })
        .await
    }
    /// Where operators come in with their account at the company.
    pub async fn company(company: Company) -> Self {
        Self::all(None, None, Way::Memory(Mutex::default()), |state| state.with_company(company)).await
    }
    /// With whatever else `dress` gives it.
    pub async fn dressed(ai: Option<Secretary>, dress: impl FnOnce(State) -> State) -> Self {
        Self::all(ai, None, Way::Memory(Mutex::default()), dress).await
    }
    pub async fn ringing(ai: Option<Secretary>, signer: Option<Signer>, way: Way) -> Self {
        Self::all(ai, signer, way, |state| state).await
    }
    async fn all(ai: Option<Secretary>, signer: Option<Signer>, way: Way, dress: impl FnOnce(State) -> State) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut push = Push::new(way);
        push.wait = std::time::Duration::from_millis(400);
        push.wait_for_call = std::time::Duration::from_millis(700);
        let state = State::open(dir.path().join("server.db").to_str().unwrap(), ai, Sms::Memory(Mutex::new(HashMap::new())), signer.into_iter().collect(), push).await.unwrap().with_files(Files::Memory(Mutex::default()));
        let state = dress(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = listener.local_addr().unwrap().to_string();
        tokio::spawn(axum::serve(listener, app(state.clone())).into_future());
        Self { base, http: reqwest::Client::new(), state, dir }
    }

    pub async fn call(&self, who: &str, method: Method, path: &str, body: Value) -> (u16, Value) {
        let reply = self
            .http
            .request(method, format!("http://{}{path}", self.base))
            .bearer_auth(who)
            .json(&body)
            .send()
            .await
            .unwrap();
        (reply.status().as_u16(), reply.json().await.unwrap_or(Value::Null))
    }
    pub async fn post(&self, who: &str, path: &str, body: Value) -> (u16, Value) {
        self.call(who, Method::POST, path, body).await
    }
    pub async fn get(&self, who: &str, path: &str) -> Value {
        let (status, body) = self.call(who, Method::GET, path, Value::Null).await;
        assert_eq!(status, 200, "{body}");
        body
    }

    /// Proves a phone number, as the app does, and returns the ticket.
    pub async fn ticket(&self, phone: &str) -> Value {
        // Tests do not wait between codes.
        chat_server::db::query("DELETE FROM sms").execute(&self.state.db).await.unwrap();
        let (status, sent) = self.post("", "/v1/phone", json!({ "phone": phone })).await;
        assert_eq!(status, 200, "{sent}");
        let (status, ticket) = self.post("", "/v1/phone/check", json!({ "request": sent["request"], "code": self.code(phone) })).await;
        assert_eq!(status, 200, "{ticket}");
        ticket
    }

    pub fn code(&self, phone: &str) -> String {
        let Sms::Memory(sent) = &self.state.sms else { panic!() };
        let code = sent.lock().unwrap()[&chat_server::phone(phone).unwrap()].clone();
        code
    }

    /// Each name gets its own number.
    pub async fn join(&self, handle: &str) -> Person {
        let n = handle.bytes().fold(7u32, |n, b| n.wrapping_mul(31).wrapping_add(b as u32)) % 100_000_000;
        self.join_as(handle, handle, &format!("090{n:08}")).await
    }

    pub async fn join_as(&self, handle: &str, name: &str, phone: &str) -> Person {
        let ticket = self.ticket(phone).await;
        assert_eq!(ticket["user"], Value::Null);
        let (status, body, person) = self.sign_up(handle, name, phone, &ticket).await;
        assert_eq!(status, 200, "{body}");
        person
    }

    pub async fn sign_up(&self, handle: &str, name: &str, phone: &str, ticket: &Value) -> (u16, Value, Person) {
        let device = keys_ask(json!({ "op": "device" }));
        let made = keys_ask(json!({ "op": "person", "account": ticket["account"], "device": device["secret"] }));
        let input = json!({ "handle": handle, "name": name, "list": made["mine"]["list"], "sealed": made["recovery"]["sealed"], "box": made["recovery"]["box"] });
        let (status, body) = self.post("", "/v1/signup", plus(input, proof(&device["secret"], ticket, "iPhone"))).await;
        let person = Person {
            id: body["user"]["id"].as_str().unwrap_or_default().into(),
            token: body["token"].as_str().unwrap_or_default().into(),
            phone: phone.into(),
            secret: device["secret"].clone(),
            key: device["public"].clone(),
            mine: made["mine"].clone(),
            recovery: made["recovery"].clone(),
        };
        (status, body, person)
    }

    /// Signs in to someone's account from a new device, which then has to wait.
    pub async fn new_device(&self, owner: &Person) -> Person {
        let device = keys_ask(json!({ "op": "device" }));
        let (status, body) = self.sign_in(&owner.phone, &device["secret"]).await;
        assert_eq!((status, &body["active"]), (200, &json!(false)), "{body}");
        Person { token: text(&body["token"]), secret: device["secret"].clone(), key: device["public"].clone(), mine: Value::Null, ..owner.clone() }
    }

    pub async fn sign_in(&self, phone: &str, secret: &Value) -> (u16, Value) {
        let ticket = self.ticket(phone).await;
        self.post("", "/v1/signin", proof(secret, &ticket, "iPad")).await
    }

    pub async fn befriend(&self, a: &Person, b: &Person, b_handle: &str) -> String {
        assert_eq!(self.post(&a.token, "/v1/friends", json!({ "handle": b_handle })).await.1["status"], "pending");
        assert_eq!(self.post(&b.token, &format!("/v1/friends/{}/accept", a.id), json!({})).await.0, 200);
        self.room(a, "direct").await
    }

    pub async fn room(&self, who: &Person, kind: &str) -> String {
        let home = self.get(&who.token, "/v1/home").await;
        text(&home["rooms"].as_array().unwrap().iter().find(|r| r["kind"] == kind).unwrap()["id"])
    }

    /// Hands in an envelope as a device would. The server cannot tell what is in it.
    pub async fn seal(&self, who: &str, room: &str, id: &str, inside: &str) -> (u16, Value) {
        self.post(who, &format!("/v1/mls/rooms/{room}/envelopes"), json!({ "id": id, "bytes": envelope(room, 0, 1, inside), "notify": true })).await
    }

    pub async fn envelopes(&self, who: &str, room: &str, after: i64) -> Vec<Value> {
        self.get(who, &format!("/v1/mls/rooms/{room}/envelopes?after={after}")).await.as_array().unwrap().clone()
    }
}

/// Shows that the device holds its key.
pub fn proof(secret: &Value, ticket: &Value, name: &str) -> Value {
    let signed = keys_ask(json!({ "op": "sign_in", "device": secret, "ticket": ticket["ticket"] }));
    json!({ "ticket": ticket["ticket"], "device": signed["public"], "signature": signed["signature"], "device_name": name })
}

/// The outside of an MLS PrivateMessage (RFC 9420, 6.3): kind 1 is a message, 3 a change.
pub fn envelope(room: &str, epoch: u64, kind: u8, inside: &str) -> String {
    use base64::Engine;
    let mut all = vec![0, 1, 0, 2, room.len() as u8];
    all.extend(room.as_bytes());
    all.extend(epoch.to_be_bytes());
    all.extend([kind, 0, 0, inside.len() as u8]);
    all.extend(inside.as_bytes());
    assert!(room.len() < 64 && inside.len() < 64);
    base64::prelude::BASE64_STANDARD.encode(all)
}

pub fn text(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}

/// What the owner's app sends after reading the bot's code.
pub fn register(owner: &Person, bot: &keys::Bot, name: &str) -> Value {
    let got = keys_ask(json!({ "op": "bot", "code": *bot.show().unwrap(), "account": owner.id, "person": owner.mine["pin"]["person"] }));
    json!({ "name": name, "list": got["mine"]["list"], "greeting": got["greeting"] })
}

/// Signs a bot in, as its program does.
pub async fn bot_in(s: &Server, key: &keys::Key) -> (u16, Value) {
    let nonce = text(&s.post("", "/v1/bots/nonce", json!({})).await.1["nonce"]);
    let signature = keys::hex::encode(&key.sign_in(&format!("bot:{nonce}")).unwrap());
    s.post("", "/v1/bots/signin", json!({ "device": keys::hex::encode(key.public()), "nonce": nonce, "signature": signature })).await
}
