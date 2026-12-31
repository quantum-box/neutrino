//! The real server as a program of its own, and people who sign up there. Build ../server first.
//! CHAT_SERVER names another program to take instead, such as server/worker-tests/chat-server.mjs.
#![allow(dead_code)]
use e2ee::{Error, device::Device, remote::{Remote, Wire}};
use keys::{DeviceList, Key, hex};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{io::{BufRead, BufReader}, path::PathBuf, process::{Child, Command, Stdio}, sync::{Arc, Mutex, mpsc}, time::Duration};

pub struct Server {
    child: Child,
    pub base: String,
    codes: Mutex<mpsc::Receiver<String>>,
    pub dir: tempfile::TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Answers a request itself, or changes what goes out.
pub type Twist = Box<dyn FnMut(&str, &str, &mut Option<Value>) -> Option<(u16, Value)> + Send>;

#[derive(Clone)]
pub struct Http {
    pub base: String,
    pub token: String,
    pub client: Client,
    /// Every answer of the server, to look for what must not be there. And how many there were.
    pub seen: Arc<Mutex<(String, usize)>>,
    /// Plays a dishonest server, a bad connection, or a modified app.
    pub twist: Arc<Mutex<Option<Twist>>>,
}

impl Wire for Http {
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut body = body;
        if let Some(t) = &mut *self.twist.lock().unwrap() && let Some(answer) = t(method, path, &mut body) {
            return answer;
        }
        let mut r = self.client.request(method.parse().unwrap(), format!("{}{path}", self.base)).bearer_auth(&self.token);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let Ok(r) = r.send() else { return (0, Value::Null) };
        let (status, text) = (r.status().as_u16(), r.text().unwrap_or_default());
        let mut seen = self.seen.lock().unwrap();
        seen.0 += &text;
        seen.1 += 1;
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

pub struct Person {
    pub id: String,
    pub phone: String,
    pub http: Http,
    pub d: Device<Remote<Http>>,
    pub list: DeviceList,
}

pub struct Account {
    pub id: String,
    pub phone: String,
    pub http: Http,
    pub list: DeviceList,
    /// The device's key.
    pub secret: String,
    /// What the person writes down.
    pub recovery: Value,
}

pub fn ask(v: Value) -> Value {
    serde_json::from_str(&keys::ffi::call(&v.to_string())).unwrap()
}

pub fn s(v: &Value) -> String {
    v.as_str().unwrap_or_else(|| panic!("no text: {v}")).into()
}

impl Server {
    pub fn start() -> Self {
        // Another program can take the port before the server does.
        (0..5).find_map(|_| Self::try_start(None)).expect("the server did not start")
    }

    /// Another one that goes on from the same data, and with the same keys.
    pub fn fork(&self) -> Self {
        (0..5).find_map(|_| Self::try_start(Some(self))).expect("the server did not start")
    }

    fn try_start(from: Option<&Self>) -> Option<Self> {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let dir = tempfile::tempdir().unwrap();
        if let Some(from) = from {
            let db = rusqlite::Connection::open(from.dir.path().join("server.db")).unwrap();
            db.execute("VACUUM INTO ?", [dir.path().join("server.db").to_str().unwrap()]).unwrap();
        }
        let program = std::env::var_os("CHAT_SERVER").map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../server/target/debug/chat-server"));
        let mut child = Command::new(program)
            .env("DATABASE_PATH", dir.path().join("server.db")).env("FILES_DIR", dir.path().join("files")).env("BIND", format!("127.0.0.1:{port}"))
            .env("SMS", "log").env("NO_COLOR", "1").env("RUST_LOG", "trace,hyper=trace").env_remove("ANTHROPIC_API_KEY")
            .stdout(Stdio::piped()).spawn().expect("build ../server first");
        let (tx, codes) = mpsc::channel();
        let (out, log) = (child.stdout.take().unwrap(), dir.path().join("log"));
        std::thread::spawn(move || {
            let mut all = std::fs::File::create(log).unwrap();
            for line in BufReader::new(out).lines().map_while(|l| l.ok()) {
                use std::io::Write;
                writeln!(all, "{line}").unwrap();
                if let Some((_, code)) = line.split_once("the code for ").and_then(|(_, l)| l.split_once(" is ")) {
                    let _ = tx.send(code.trim().into());
                }
            }
        });
        let mut me = Self { child, base: format!("http://127.0.0.1:{port}"), codes: Mutex::new(codes), dir };
        for _ in 0..200 {
            if me.http("").call("GET", "/health", None).0 == 200 && me.has_begun() {
                // When another server took the port first, that one has answered, and this one is about to end.
                std::thread::sleep(Duration::from_millis(100));
                return me.child.try_wait().unwrap().is_none().then_some(me);
            }
            if me.child.try_wait().unwrap().is_some() {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }

    /// Whether this very server has made its tables.
    fn has_begun(&self) -> bool {
        rusqlite::Connection::open_with_flags(self.dir.path().join("server.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .and_then(|db| {
                db.busy_timeout(Duration::from_secs(5))?;
                db.query_row("SELECT count(*) FROM sms", [], |_| Ok(()))
            }).is_ok()
    }

    pub fn http(&self, token: &str) -> Http {
        Http { base: self.base.clone(), token: token.into(), client: Client::builder().timeout(Duration::from_secs(20)).build().unwrap(), seen: Arc::default(), twist: Arc::default() }
    }

    pub fn ok(&self, token: &str, method: &str, path: &str, body: Value) -> Value {
        let (status, v) = self.http(token).call(method, path, Some(body));
        assert_eq!(status, 200, "{method} {path}: {v}");
        v
    }

    pub fn ticket(&self, phone: &str) -> Value {
        // This test does not wait a minute between two codes.
        let db = rusqlite::Connection::open(self.dir.path().join("server.db")).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        db.execute("DELETE FROM sms", []).unwrap();
        let sent = self.ok("", "POST", "/v1/phone", json!({ "phone": phone }));
        let code = self.codes.lock().unwrap().recv_timeout(Duration::from_secs(5)).unwrap();
        self.ok("", "POST", "/v1/phone/check", json!({ "request": sent["request"], "code": code }))
    }

    pub fn device(&self, http: Http, file: &str, id: &str, list: &DeviceList, secret: &Value) -> Device<Remote<Http>> {
        let db = rusqlite::Connection::open(self.dir.path().join(file)).unwrap();
        db.execute_batch("PRAGMA key = 'test'").unwrap();
        let key = Key::from_bytes(&hex::decode(&s(secret)).unwrap()).unwrap();
        Device::over(db, Remote::new(http), id, &list.person, &key.pair, true).unwrap()
    }

    /// Without anything on the device yet.
    pub fn sign_up(&self, handle: &str, phone: &str) -> Account {
        let ticket = self.ticket(phone);
        let device = ask(json!({ "op": "device" }));
        let made = ask(json!({ "op": "person", "account": ticket["account"], "device": device["secret"] }));
        let signed = ask(json!({ "op": "sign_in", "device": device["secret"], "ticket": ticket["ticket"] }));
        let v = self.ok("", "POST", "/v1/signup", json!({
            "handle": handle, "name": handle, "list": made["mine"]["list"], "sealed": made["recovery"]["sealed"], "box": made["recovery"]["box"],
            "ticket": ticket["ticket"], "device": signed["public"], "signature": signed["signature"], "device_name": "iPhone" }));
        let (id, list) = (s(&v["user"]["id"]), serde_json::from_str(&s(&made["mine"]["list"])).unwrap());
        let http = self.http(&s(&v["token"]));
        Account { id, phone: phone.into(), http, list, secret: s(&device["secret"]), recovery: made["recovery"].clone() }
    }

    pub fn join(&self, handle: &str, phone: &str) -> Person {
        let a = self.sign_up(handle, phone);
        let mut d = self.device(a.http.clone(), handle, &a.id, &a.list, &a.secret.into());
        d.restock().unwrap();
        Person { id: a.id, phone: a.phone, http: a.http, d, list: a.list }
    }

    /// A further device of the same person, approved by the first.
    pub fn further(&self, old: &mut Person, file: &str) -> Person {
        let (ticket, device) = (self.ticket(&old.phone), ask(json!({ "op": "device" })));
        let signed = ask(json!({ "op": "sign_in", "device": device["secret"], "ticket": ticket["ticket"] }));
        let v = self.ok("", "POST", "/v1/signin", json!({
            "ticket": ticket["ticket"], "device": signed["public"], "signature": signed["signature"], "device_name": "iPad" }));
        let http = self.http(&s(&v["token"]));
        let mut d = self.device(http.clone(), file, &old.id, &old.list, &device["secret"]);
        assert!(matches!(d.restock(), Err(Error::Server(403, _))), "nothing works before it is approved");
        old.d.set_listed(&d.key, true).unwrap();
        d.restock().unwrap();
        Person { id: old.id.clone(), phone: old.phone.clone(), http, d, list: old.list.clone() }
    }

    pub fn befriend(&self, a: &mut Person, b: &mut Person, b_handle: &str) {
        self.ok(&a.http.token, "POST", "/v1/friends", json!({ "handle": b_handle }));
        self.ok(&b.http.token, "POST", &format!("/v1/friends/{}/accept", a.id), json!({}));
        a.d.befriend(&b.id).unwrap();
        b.d.befriend(&a.id).unwrap();
    }

    pub fn direct(&self, p: &Person) -> String {
        let home = self.ok(&p.http.token, "GET", "/v1/home", Value::Null);
        s(&home["rooms"].as_array().unwrap().iter().find(|r| r["kind"] == "direct").unwrap()["id"])
    }
}

