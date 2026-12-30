//! The program itself against the real server, with a person's phone on the other side.
//! Build ../server first.
#[path = "../../e2ee/tests/harness/mod.rs"]
mod harness;
use harness::*;
use keys::{Key, hex};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, fs, io::{BufRead, BufReader}, os::unix::fs::PermissionsExt, path::{Path, PathBuf}, process::{Child, Command, Stdio}, sync::mpsc, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use vault::{Vault, talk::Talk};

/// Notes what it is given and says it back. "quit" ends it.
const PROGRAM: &str = r#"
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    with open(sys.argv[1], "a") as f: f.write(m["id"] + " " + m["text"] + "\n")
    if m["text"] == "quit": sys.exit(3)
    try:
        print("not json", flush=True)
        print(json.dumps({"text": "echo " + m["text"]}), flush=True)
    except BrokenPipeError: pass # The bot was killed. What it had handed over still counts.
"#;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

struct Phone {
    a: Account,
    vault: Vault,
    talk: Talk<Http>,
    direct: HashMap<String, String>,
}

impl Phone {
    fn over(w: &Server, a: Account, file: &str) -> Self {
        let file = w.dir.path().join(file);
        let (vault, _) = Vault::open(&file, &[7; 32], &[], "1").unwrap();
        let key = Key::from_bytes(&hex::decode(&a.secret).unwrap()).unwrap();
        let talk = Talk::begin(&file, &[7; 32], a.http.clone(), &a.id, &a.list.person, &key).unwrap();
        let mut p = Self { a, vault, talk, direct: HashMap::new() };
        p.sync();
        p
    }

    fn new(w: &Server, handle: &str, phone: &str) -> Self {
        Self::over(w, w.sign_up(handle, phone), handle)
    }

    fn sync(&mut self) {
        let mine = serde_json::to_string(&self.a.list).unwrap();
        let _ = self.talk.sync(&[], &mine, &self.direct, now()).unwrap();
    }

    /// Reads the code from the bot's screen. Returns the bot's number and the room with it.
    fn add(&mut self, w: &Server, code: &str) -> (String, String) {
        let got = ask(json!({ "op": "bot", "code": code, "account": self.a.id, "person": hex::encode(&self.a.list.person) }));
        let list: keys::DeviceList = serde_json::from_str(&s(&got["mine"]["list"])).unwrap();
        self.talk.device.pins.insert(list.account.clone(), list.person.clone());
        let id = s(&w.ok(&self.a.http.token, "POST", "/v1/bots", json!({ "name": "MARK-bot", "list": got["mine"]["list"], "greeting": got["greeting"] }))["id"]);
        assert_eq!(id, list.account);
        let room = self.room_with(w, &id);
        self.direct.insert(room.clone(), id.clone());
        (id, room)
    }

    fn room_with(&self, w: &Server, id: &str) -> String {
        let home = w.ok(&self.a.http.token, "GET", "/v1/home", Value::Null);
        s(&home["rooms"].as_array().unwrap().iter().find(|r| r["members"].as_array().unwrap().iter().any(|m| m["id"] == id)).unwrap()["id"])
    }

    fn say(&mut self, room: &str, id: &str, text: &str) {
        self.vault.queue(id, room, text, now()).unwrap();
        let with = self.direct.get(room).cloned();
        let start = Instant::now();
        // The bot may not have left its first keys yet.
        while let Err(e) = self.talk.send(id, room, with.as_deref(), "", text) {
            assert!(start.elapsed() < Duration::from_secs(20), "{e}");
            std::thread::sleep(Duration::from_millis(100));
            self.sync();
        }
    }

    fn screen(&mut self, room: &str) -> Vec<String> {
        self.vault.page(room, 1000).unwrap().0.iter().filter(|m| m["kind"] == "").map(|m| s(&m["body"])).collect()
    }

    fn wait(&mut self, room: &str, text: &str) {
        let start = Instant::now();
        while !self.screen(room).iter().any(|t| t == text) {
            assert!(start.elapsed() < Duration::from_secs(20), "no {text:?} in {:?}", self.screen(room));
            std::thread::sleep(Duration::from_millis(100));
            self.sync();
        }
    }
}

struct Running {
    child: Child,
    said: mpsc::Receiver<String>,
    all: Vec<String>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Running {
    /// The next line on its screen that has this in it.
    fn line(&mut self, what: &str) -> String {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let Ok(line) = self.said.recv_timeout(end.saturating_duration_since(Instant::now())) else { panic!("no {what:?} in {:#?}", self.all) };
            self.all.push(line.clone());
            if line.contains(what) {
                return line;
            }
        }
    }

    fn end(&mut self) -> i32 {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                return s.code().unwrap();
            }
            assert!(Instant::now() < end, "still running: {:#?}", self.said.try_iter().collect::<Vec<_>>());
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// With another program than the one above.
fn run_this(w: &Server, name: &str, program: &str) -> Running {
    let file = w.dir.path().join(format!("{name}.py"));
    fs::write(&file, program).unwrap();
    begin_running(w, name, &file)
}

fn run(w: &Server, name: &str) -> Running {
    let program = w.dir.path().join("program.py");
    // Once only. The program of an earlier run may still be about to read it.
    if !program.exists() {
        fs::write(&program, PROGRAM).unwrap();
    }
    begin_running(w, name, &program)
}

fn begin_running(w: &Server, name: &str, program: &Path) -> Running {
    let folder = w.dir.path().join(name);
    let mut child = Command::new(env!("CARGO_BIN_EXE_musubi-bot"))
        .arg(&folder).args(["--server", &w.base, "--", "/usr/bin/python3", "-I"]).arg(program).arg(heard_in(w, name))
        .stderr(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let (tell, said) = mpsc::channel();
    let screen = child.stderr.take().unwrap();
    std::thread::spawn(move || for l in BufReader::new(screen).lines().map_while(|l| l.ok()) { let _ = tell.send(l); });
    Running { child, said, all: vec![] }
}

fn heard_in(w: &Server, name: &str) -> PathBuf {
    w.dir.path().join(format!("{name}-heard"))
}

fn heard(w: &Server, name: &str) -> Vec<String> {
    fs::read_to_string(heard_in(w, name)).unwrap_or_default().lines().map(str::to_owned).collect()
}

fn db(w: &Server) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(w.dir.path().join("server.db")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db
}

fn kept(folder: &Path) -> Value {
    serde_json::from_slice(&fs::read(folder.join("key.json")).unwrap()).unwrap()
}

/// A bot that has its owner and has answered once.
fn begin(w: &Server) -> (Phone, Running, String, String) {
    let mut hana = Phone::new(w, "hana", "09000000001");
    let mut bot = run(w, "bot");
    let code = bot.line("MUSUBI-BOT:");
    let (id, room) = hana.add(w, &code);
    bot.line("hana（@hana）さんのボットになりました");
    bot.line("動いています");
    hana.say(&room, "m1", "MARK-hello");
    hana.wait(&room, "echo MARK-hello");
    (hana, bot, id, room)
}

#[test]
fn a_bot_answers_its_owner_and_nobody_else_can_read_it() {
    let w = Server::start();
    let (mut hana, mut bot, id, room) = begin(&w);
    let folder = w.dir.path().join("bot");
    assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(fs::metadata(folder.join("key.json")).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(kept(&folder)["code"].is_null(), "the secret of the code is not kept");
    // Neither the server's files nor the bot's own say what was said.
    for file in [w.dir.path().join("server.db"), w.dir.path().join("server.db-wal"), w.dir.path().join("log"), folder.join("messages.db")] {
        let all = fs::read(file).unwrap_or_default();
        assert!(!all.windows(10).any(|b| b == b"MARK-hello"));
    }
    // It keeps no copy at the server.
    let copies: i64 = db(&w).query_row("SELECT count(*) FROM history_logs WHERE user_id = ?", [&id], |r| r.get(0)).unwrap();
    assert_eq!(copies, 0);
    // Several at once, in order.
    for n in 0..5 {
        hana.say(&room, &format!("n{n}"), &format!("{n}"));
    }
    hana.wait(&room, "echo 4");
    let answers: Vec<String> = hana.screen(&room).into_iter().filter(|t| t.starts_with("echo ")).collect();
    assert_eq!(answers, ["echo MARK-hello", "echo 0", "echo 1", "echo 2", "echo 3", "echo 4"]);
    // A second one with the same keys does not start.
    let mut second = run(&w, "bot");
    second.line("すでに動いています");
    assert_eq!(second.end(), 1);
    hana.say(&room, "q", "quit");
    assert_eq!(bot.end(), 3);
}

#[test]
fn after_a_break_it_goes_on_where_it_was() {
    let w = Server::start();
    let (mut hana, bot, id, room) = begin(&w);
    drop(bot);
    hana.say(&room, "m2", "while away");
    // The server may say what it likes about how far it had read.
    db(&w).execute("UPDATE members SET last_read = 0 WHERE user_id = ?", [&id]).unwrap();
    let bot = run(&w, "bot");
    hana.wait(&room, "echo while away");
    assert_eq!(heard(&w, "bot"), ["m1 MARK-hello", "m2 while away"]);
    drop(bot);
    // Without its file it cannot know what it was given, so it is given nothing old again.
    let folder = w.dir.path().join("bot");
    fs::write(folder.join(s(&kept(&folder)["file"])), "damaged").unwrap();
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(folder.join(format!("{}{end}", s(&kept(&folder)["file"]))));
    }
    let _bot = run(&w, "bot");
    let start = Instant::now();
    let mut n = 0;
    while !hana.screen(&room).iter().any(|t| t.starts_with("echo back")) {
        assert!(start.elapsed() < Duration::from_secs(40), "{:?}", heard(&w, "bot"));
        n += 1;
        hana.say(&room, &format!("back{n}"), &format!("back{n}"));
        std::thread::sleep(Duration::from_secs(1));
        hana.sync();
    }
    assert_eq!(heard(&w, "bot").iter().filter(|l| l.contains("hello") || l.contains("away")).count(), 2);
}

#[test]
fn killed_twenty_times_it_answers_everything() {
    let w = Server::start();
    let (mut hana, bot, _, room) = begin(&w);
    drop(bot);
    for n in 0..20 {
        hana.say(&room, &format!("k{n}"), &format!("k{n}"));
        let bot = run(&w, "bot");
        std::thread::sleep(Duration::from_millis(60 * n));
        drop(bot);
    }
    let bot = run(&w, "bot");
    hana.say(&room, "last", "last");
    hana.wait(&room, "echo last");
    let got: Vec<String> = heard(&w, "bot");
    let ids: HashSet<&str> = got.iter().map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(ids.len(), 22, "each was given to the program: {got:?}");
    // How often it was stopped right after giving something, and gives that again, depends on how
    // busy this computer is. But once it has written down what was given, nothing old comes again.
    std::thread::sleep(Duration::from_secs(3));
    drop(bot);
    let _bot = run(&w, "bot");
    hana.say(&room, "after", "after");
    hana.wait(&room, "echo after");
    assert_eq!(heard(&w, "bot")[got.len()..].iter().map(|l| l.split(' ').next().unwrap()).collect::<Vec<_>>(), ["after"]);
}

#[test]
fn it_listens_to_its_owner_only() {
    let w = Server::start();
    let (mut hana, _bot, id, room) = begin(&w);
    let bot_list = s(&w.ok(&hana.a.http.token, "GET", "/v1/home", Value::Null)["lists"][&id]);
    let mut eve = Phone::new(&w, "eve", "09000000002");
    // The server makes a chat for her with the bot, and one that looks like a group.
    let d = db(&w);
    d.execute("INSERT INTO friends (user_id, friend_id, status) SELECT ?1, ?2, status FROM friends WHERE status != 'pending' LIMIT 1", [&eve.a.id, &id]).unwrap();
    let hers = "00000000-0000-4000-8000-00000000e0e0";
    let copy = |table: &str, set: &[(&str, &str)], from: &str| {
        let columns: Vec<String> = d.prepare(&format!("SELECT name FROM pragma_table_info('{table}')")).unwrap().query_map([], |r| r.get(0)).unwrap().map(|c| c.unwrap()).collect();
        let values: Vec<String> = columns.iter().map(|c| set.iter().find(|(k, _)| k == c).map_or(c.clone(), |(_, v)| format!("'{v}'"))).collect();
        d.execute(&format!("INSERT INTO {table} ({}) SELECT {} FROM {table} WHERE {from}", columns.join(","), values.join(",")), []).unwrap()
    };
    assert_eq!(copy("rooms", &[("id", hers), ("epoch", "0"), ("direct_key", "eve")], &format!("id = '{room}'")), 1);
    assert_eq!(copy("members", &[("room_id", hers)], &format!("room_id = '{room}' AND user_id = '{id}'")), 1);
    assert_eq!(copy("members", &[("room_id", hers), ("user_id", &eve.a.id)], &format!("room_id = '{room}' AND user_id = '{id}'")), 1);
    let list: keys::DeviceList = serde_json::from_str(&bot_list).unwrap();
    eve.talk.device.pins.insert(id.clone(), list.person);
    eve.direct.insert(hers.into(), id.clone());
    eve.vault.queue("e1", hers, "from eve", now()).unwrap();
    let sent = eve.talk.send("e1", hers, Some(&id), "", "from eve");
    // Whether or not it went out, the program never hears of it, and its owner still gets answers.
    hana.say(&room, "m2", "still there?");
    hana.wait(&room, "echo still there?");
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(heard(&w, "bot"), ["m1 MARK-hello", "m2 still there?"], "{sent:?}");
}

#[test]
fn a_false_owner_is_refused() {
    let w = Server::start();
    let mut hana = Phone::new(&w, "hana", "09000000001");
    let eve = Phone::new(&w, "eve", "09000000002");
    let mut bot = run(&w, "bot");
    let code = bot.line("MUSUBI-BOT:");
    drop(bot);
    let (id, _) = hana.add(&w, &code);
    // The server has seen the list, but not the secret in the code. It makes a greeting of its own.
    let (other, _) = keys::Bot::generate().unwrap();
    let greeting = other.greet(&keys::Owner { account: eve.a.id.clone(), person: eve.a.list.person.clone() }).unwrap();
    db(&w).execute("UPDATE bots SET greeting = ? WHERE user_id = ?", [&hex::encode(&greeting), &id]).unwrap();
    let mut bot = run(&w, "bot");
    bot.line("持ち主を確かめられませんでした");
    assert_eq!(bot.end(), 1);
    assert!(kept(&w.dir.path().join("bot"))["owner"].is_null());
    assert!(heard(&w, "bot").is_empty());
}

#[test]
fn a_deleted_bot_stops() {
    let w = Server::start();
    let (hana, mut bot, id, _) = begin(&w);
    w.ok(&hana.a.http.token, "DELETE", &format!("/v1/friends/{id}"), json!({}));
    bot.line("削除されました");
    assert_eq!(bot.end(), 1);
    let mut again = run(&w, "bot");
    again.line("削除されました");
    assert_eq!(again.end(), 1);
}

#[test]
fn every_phone_of_its_owner_can_talk_to_it() {
    let w = Server::start();
    let (mut hana, _bot, id, room) = begin(&w);
    let (ticket, device) = (w.ticket(&hana.a.phone), ask(json!({ "op": "device" })));
    let signed = ask(json!({ "op": "sign_in", "device": device["secret"], "ticket": ticket["ticket"] }));
    let v = w.ok("", "POST", "/v1/signin", json!({ "ticket": ticket["ticket"], "device": signed["public"], "signature": signed["signature"], "device_name": "iPad" }));
    let changed = ask(json!({ "op": "change", "account": hana.a.id, "list": serde_json::to_string(&hana.a.list).unwrap(), "device": hana.a.secret, "add": [signed["public"]], "remove": [] }));
    let new = s(&changed["list"]);
    w.ok(&hana.a.http.token, "PUT", "/v1/keys/list", json!({ "list": new }));
    hana.a.list = serde_json::from_str(&new).unwrap();
    hana.sync();
    let a = Account { id: hana.a.id.clone(), phone: String::new(), http: w.http(&s(&v["token"])), list: hana.a.list.clone(), secret: s(&device["secret"]), recovery: Value::Null };
    let mut ipad = Phone::over(&w, a, "hana-ipad");
    ipad.talk.device.pins.insert(id.clone(), hana.talk.device.pins[&id].clone());
    ipad.direct = hana.direct.clone();
    ipad.say(&room, "i1", "from the iPad");
    ipad.wait(&room, "echo from the iPad");
    hana.wait(&room, "echo from the iPad");
}

/// A bot whose owner has added it, running this program.
fn begin_with(w: &Server, program: &str) -> (Phone, Running, String, String) {
    let mut hana = Phone::new(w, "hana", "09000000001");
    let mut bot = run_this(w, "bot", program);
    let (id, room) = hana.add(w, &bot.line("MUSUBI-BOT:"));
    bot.line("動いています");
    (hana, bot, id, room)
}

#[test]
fn a_line_that_is_no_text_does_not_stop_it() {
    let w = Server::start();
    let (mut hana, _bot, _, room) = begin_with(&w, r#"
import json, sys
sys.stdout.buffer.write(b"\x82\xa0\n"); sys.stdout.flush()
for line in sys.stdin: print(json.dumps({"text": "echo " + json.loads(line)["text"]}), flush=True)
"#);
    hana.say(&room, "m1", "hello");
    hana.wait(&room, "echo hello");
}

#[test]
fn a_program_that_never_reads_can_still_talk() {
    let w = Server::start();
    let (mut hana, _bot, _, room) = begin_with(&w, r#"
import json, time, os, sys
while not os.path.exists(sys.argv[1]): time.sleep(0.1)
print(json.dumps({"text": "still here"}), flush=True)
time.sleep(60)
"#);
    // More than fits between the two programs.
    for n in 0..8 {
        hana.say(&room, &format!("m{n}"), &"あ".repeat(9000));
    }
    std::thread::sleep(Duration::from_secs(2));
    fs::write(heard_in(&w, "bot"), "").unwrap();
    hana.wait(&room, "still here");
}

#[test]
fn it_ends_with_its_program_even_if_a_helper_lives_on() {
    let w = Server::start();
    let (mut hana, mut bot, _, room) = begin_with(&w, r#"
import subprocess, sys
subprocess.Popen(["/bin/sleep", "20"], stdin=subprocess.DEVNULL)
sys.stdin.readline()
print('{"text": "bye"}', flush=True)
sys.exit(5)
"#);
    let start = Instant::now();
    hana.say(&room, "m1", "hello");
    assert_eq!(bot.end(), 5);
    assert!(start.elapsed() < Duration::from_secs(15));
    hana.wait(&room, "bye");
}

/// One that answers and ends at once is not given the same line again by the next start.
#[test]
fn a_program_for_one_line_gets_each_line_once() {
    let w = Server::start();
    let once = r#"
import json, sys
m = json.loads(sys.stdin.readline())
with open(sys.argv[1], "a") as f: f.write(m["text"] + "\n")
print(json.dumps({"text": "echo " + m["text"]}), flush=True)
"#;
    let (mut hana, mut bot, _, room) = begin_with(&w, once);
    let mut said = vec![];
    for n in 0..15 {
        said.push(format!("m{n}"));
        hana.say(&room, &format!("m{n}"), &format!("m{n}"));
        assert_eq!(bot.end(), 0);
        assert_eq!(heard(&w, "bot"), said);
        bot = run_this(&w, "bot", once);
    }
}

#[test]
fn what_it_said_last_is_sent_once_the_server_is_back() {
    let w = Server::start();
    let (mut hana, mut bot, _, room) = begin_with(&w, r#"
import sys, time
sys.stdin.readline()
time.sleep(2)
print('{"text": "last words"}', flush=True)
"#);
    // The server takes no message for a while.
    let d = db(&w);
    d.execute_batch("CREATE TRIGGER no BEFORE INSERT ON envelopes WHEN (SELECT count(*) FROM blocked) > 0 BEGIN SELECT RAISE(ABORT, 'no'); END; CREATE TABLE blocked(x);").unwrap();
    hana.say(&room, "m1", "hello");
    d.execute("INSERT INTO blocked VALUES (1)", []).unwrap();
    std::thread::sleep(Duration::from_secs(5));
    assert!(bot.child.try_wait().unwrap().is_none(), "it still has something to send");
    d.execute("DELETE FROM blocked", []).unwrap();
    assert_eq!(bot.end(), 0);
    hana.wait(&room, "last words");
}

#[test]
fn a_lost_session_is_won_back() {
    let w = Server::start();
    let (mut hana, _bot, id, room) = begin(&w);
    db(&w).execute("DELETE FROM sessions WHERE user_id = ?", [&id]).unwrap();
    hana.say(&room, "m2", "again");
    hana.wait(&room, "echo again");
}

#[test]
fn what_a_slow_program_has_not_read_is_not_lost() {
    let w = Server::start();
    let slow = r#"
import json, sys, time
for line in sys.stdin:
    with open(sys.argv[1], "a") as f: f.write(json.loads(line)["text"] + "\n")
    time.sleep(4)
"#;
    let (mut hana, bot, _, room) = begin_with(&w, slow);
    for n in 0..4 {
        hana.say(&room, &format!("m{n}"), &format!("m{n}"));
    }
    std::thread::sleep(Duration::from_secs(2));
    drop(bot);
    assert_eq!(heard(&w, "bot"), ["m0"]);
    let _bot = run_this(&w, "bot", &slow.replace("sleep(4)", "sleep(0)"));
    let start = Instant::now();
    while !heard(&w, "bot").contains(&"m3".to_owned()) {
        assert!(start.elapsed() < Duration::from_secs(20), "{:?}", heard(&w, "bot"));
        std::thread::sleep(Duration::from_millis(100));
    }
    // The slow program outlives its bot by a few seconds, and may still write down what it had got.
    let mut all = heard(&w, "bot");
    let mut seen = HashSet::new();
    all.retain(|l| seen.insert(l.clone()));
    assert_eq!(all, ["m0", "m1", "m2", "m3"]);
}

#[test]
fn damage_that_shows_late_does_not_end_every_start() {
    for table in ["outgoing", "openmls_sqlite_storage_migrations"] {
        damage(table);
    }
}

fn damage(table: &str) {
    use std::os::unix::fs::FileExt;
    let w = Server::start();
    let (mut hana, bot, _, room) = begin(&w);
    for n in 0..30 {
        hana.say(&room, &format!("n{n}"), &format!("{n} {}", "x".repeat(500)));
    }
    hana.wait(&room, &format!("echo 29 {}", "x".repeat(500)));
    drop(bot);
    let folder = w.dir.path().join("bot");
    let name = s(&kept(&folder)["file"]);
    // Everything into the one file, so that the damage is not in a copy.
    let key = s(&kept(&folder)["vault_key"]);
    let d = rusqlite::Connection::open(folder.join(&name)).unwrap();
    d.execute_batch(&format!("PRAGMA key = \"x'{key}'\"; PRAGMA wal_checkpoint(TRUNCATE);")).unwrap();
    // Every table's own pages, but not the first ones that are read at the start.
    let page: i64 = d.query_row("SELECT rootpage FROM sqlite_schema WHERE name = ?", [table], |r| r.get(0)).unwrap();
    drop(d);
    let file = fs::OpenOptions::new().write(true).open(folder.join(&name)).unwrap();
    file.write_all_at(&[0x5a; 100], (page as u64 - 1) * 4096 + 200).unwrap();
    drop(file);
    let mut bot = run(&w, "bot");
    if !(0..100).any(|_| { std::thread::sleep(Duration::from_millis(100)); bot.child.try_wait().unwrap().is_some() }) {
        // Replaced at once.
        assert_ne!(s(&kept(&folder)["file"]), name);
        return;
    }
    assert_ne!(s(&kept(&folder)["file"]), name);
    let mut bot = run(&w, "bot");
    bot.line("動いています");
}
