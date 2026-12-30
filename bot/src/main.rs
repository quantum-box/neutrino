//! Runs a program as a bot. Messages go to it as lines of JSON, and what it prints goes back,
//! encrypted between this machine and its owner's devices.

mod place;

use e2ee::{Error as Trouble, device::new_id, remote::Wire};
use keys::{Bot, Key, Owner, fingerprint, hex};
use place::Place;
use qrcode::{EcLevel, QrCode, render::unicode::Dense1x2};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{collections::HashMap, io::{BufRead, BufReader, Write}, net::TcpStream, os::fd::AsRawFd, path::PathBuf, process::{Child, Command, ExitCode, Stdio}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc}, thread, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use tungstenite::{WebSocket, client::IntoClientRequest, stream::MaybeTlsStream};
use vault::{Error, Vault, talk::Talk};

const USAGE: &str = "使い方: musubi-bot <フォルダー> [--server https://...] -- <コマンド> [引数...]
  フォルダー   このボットの鍵とメッセージの置き場所。最初は空で始めます
  コマンド     1行に1つ {\"id\",\"text\",\"at\"} を受け取り、{\"text\"} を1行で返すプログラム。
               渡した後にコマンドが止まると、その文は渡し直しません";
const MOST_LETTERS: usize = 10_000;

/// Why the program ends.
#[derive(Debug)]
pub enum Stop {
    Because(String),
    /// Its file of messages could not be read.
    Unreadable,
}

impl Stop {
    fn new(text: impl Into<String>) -> Self {
        Self::Because(text.into())
    }
}

impl From<Error> for Stop {
    fn from(e: Error) -> Self {
        match e {
            Error::Unreadable => Self::Unreadable,
            e => Self::Because(format!("メッセージを保存できません: {e}")),
        }
    }
}

fn deleted() -> Stop {
    Stop::new("このボットは削除されました。もう一度使うには、フォルダーを空にしてから始め、アプリで追加し直してください")
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// The way to the server, with the session of this bot. It is kept in memory only.
#[derive(Clone)]
struct Line {
    server: String,
    client: Client,
    token: Arc<Mutex<String>>,
}

impl Wire for Line {
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let Ok(method) = method.parse() else { return (0, Value::Null) };
        let mut r = self.client.request(method, format!("{}{path}", self.server)).bearer_auth(self.token.lock().unwrap().as_str());
        if let Some(b) = body {
            r = r.json(&b);
        }
        let Ok(r) = r.send() else { return (0, Value::Null) };
        let status = r.status().as_u16();
        // An answer that broke off is none.
        match r.bytes() {
            Ok(b) => (status, serde_json::from_slice(&b).unwrap_or(Value::Null)),
            Err(_) => (0, Value::Null),
        }
    }
}

enum SignIn {
    /// With the greeting from its owner.
    Done(String),
    /// Nobody has added it, or it was deleted.
    Unknown,
    NoAnswer,
}

impl Line {
    fn sign_in(&self, key: &Key) -> Result<SignIn, Stop> {
        let nonce = self.call("POST", "/v1/bots/nonce", None).1["nonce"].as_str().unwrap_or_default().to_owned();
        let signature = key.sign_in(&format!("bot:{nonce}")).map_err(|_| Stop::new("鍵を使えませんでした"))?;
        let (status, v) = self.call("POST", "/v1/bots/signin", Some(json!({ "device": hex::encode(key.public()), "nonce": nonce, "signature": hex::encode(&signature) })));
        Ok(match (status, v["session"]["token"].as_str(), v["greeting"].as_str()) {
            (200, Some(token), Some(greeting)) => {
                *self.token.lock().unwrap() = token.into();
                SignIn::Done(greeting.into())
            }
            (404, ..) if v["error"].is_string() => SignIn::Unknown,
            _ => SignIn::NoAnswer,
        })
    }

    /// The same, but waits for the server. Nothing if nobody has added the bot.
    fn wait_to_sign_in(&self, key: &Key) -> Result<Option<String>, Stop> {
        let mut told = false;
        loop {
            match self.sign_in(key)? {
                SignIn::Done(greeting) => return Ok(Some(greeting)),
                SignIn::Unknown => return Ok(None),
                SignIn::NoAnswer if !told => {
                    eprintln!("サーバーにつながりません。つながるまで待ちます（{}）", self.server);
                    told = true;
                }
                SignIn::NoAnswer => {}
            }
            thread::sleep(Duration::from_secs(5));
        }
    }

    /// Never waits for longer than the limits, however the other side behaves.
    fn hear(&self) -> Option<WebSocket<MaybeTlsStream<TcpStream>>> {
        let mut request = format!("{}/v1/ws", self.server.replacen("http", "ws", 1)).into_client_request().ok()?;
        request.headers_mut().insert("authorization", format!("Bearer {}", self.token.lock().unwrap()).parse().ok()?);
        let places = reqwest::Url::parse(&self.server).ok()?.socket_addrs(|| None).ok()?;
        let stream = places.iter().find_map(|a| TcpStream::connect_timeout(a, Duration::from_secs(15)).ok())?;
        // The server says something every 25 seconds.
        stream.set_read_timeout(Some(Duration::from_secs(70))).ok()?;
        stream.set_write_timeout(Some(Duration::from_secs(30))).ok()?;
        Some(tungstenite::client_tls(request, stream).ok()?.0)
    }
}

enum Event {
    /// Something is new, or the line was down for a while.
    Bell,
    Answer(String),
    /// The program was given everything up to this place in the chat.
    Given(i64),
    /// The program has ended, with this status.
    End(i32),
}

/// Rings whenever the server has something. What it says is not used, only that it says something.
fn listen(line: Line, tell: mpsc::Sender<Event>) {
    thread::spawn(move || {
        let mut wait = 1;
        loop {
            if let Some(mut socket) = line.hear() {
                while let Ok(message) = socket.read() {
                    wait = 1;
                    if message.is_text() && tell.send(Event::Bell).is_err() {
                        return;
                    }
                }
            }
            if tell.send(Event::Bell).is_err() {
                return;
            }
            thread::sleep(Duration::from_secs(wait));
            wait = (wait * 2).min(60);
        }
    });
}

/// The bot's own program. Nothing here waits for it: it may be slow, or never read what it is given.
struct Program {
    child: Arc<Mutex<Child>>,
    /// Lines for it, each with its place in the chat. A place without a line is only passed by.
    give: mpsc::Sender<(i64, Option<String>)>,
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.lock().unwrap().kill();
    }
}

/// Whether everything in the pipe was read. Only its reading end can tell.
fn is_empty(pipe: &std::io::PipeReader) -> bool {
    let mut left: libc::c_int = 0;
    unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &mut left) == 0 && left == 0 }
}

fn start(command: &[String], tell: &mpsc::Sender<Event>) -> Result<Program, Stop> {
    let cannot = |_| Stop::new("コマンドとやりとりできません");
    let (theirs, mut input) = std::io::pipe().map_err(cannot)?;
    let unread = theirs.try_clone().map_err(cannot)?;
    let mut child = Command::new(&command[0]).args(&command[1..]).stdin(theirs).stdout(Stdio::piped()).spawn().map_err(|e| Stop::new(format!("{} を始められません: {e}", command[0])))?;
    let output = child.stdout.take().ok_or(Stop::new("コマンドとやりとりできません"))?;
    let child = Arc::new(Mutex::new(child));
    let (give, lines) = mpsc::channel::<(i64, Option<String>)>();
    let (given, reader_of) = (tell.clone(), child.clone());
    // While a line is on its way. That it was read must be known before the end is.
    let giving = Arc::new(AtomicBool::new(false));
    let busy = giving.clone();
    thread::spawn(move || {
        for (place, line) in lines {
            if let Some(line) = line {
                busy.store(true, Ordering::SeqCst);
                if writeln!(input, "{line}").and_then(|()| input.flush()).is_err() {
                    return busy.store(false, Ordering::SeqCst);
                }
                // Not given before it is read: what still lies in the pipe is lost if either side stops.
                loop {
                    let has_ended = !matches!(reader_of.lock().unwrap().try_wait(), Ok(None));
                    if is_empty(&unread) {
                        break;
                    }
                    if has_ended {
                        return busy.store(false, Ordering::SeqCst);
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }
            let sent = given.send(Event::Given(place));
            busy.store(false, Ordering::SeqCst);
            if sent.is_err() {
                return;
            }
        }
    });
    let answers = tell.clone();
    let reader = thread::spawn(move || {
        let mut output = BufReader::new(output);
        let mut line = vec![];
        while output.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            let said = std::mem::take(&mut line);
            if said.trim_ascii().is_empty() {
                continue;
            }
            let text = serde_json::from_slice::<Value>(&said).ok().and_then(|v| v["text"].as_str().map(|t| t.trim().to_owned())).filter(|t| !t.is_empty() && t.chars().count() <= MOST_LETTERS);
            let Some(text) = text else {
                eprintln!("{{\"text\": \"...\"}}（{MOST_LETTERS}文字まで）の形ではない行は送りません");
                continue;
            };
            if answers.send(Event::Answer(text)).is_err() {
                return;
            }
        }
    });
    let (watched, tell) = (child.clone(), tell.clone());
    thread::spawn(move || {
        let status = loop {
            match watched.lock().unwrap().try_wait() {
                Ok(None) => {}
                Ok(Some(status)) => break status.code().unwrap_or(1),
                Err(_) => break 1,
            }
            thread::sleep(Duration::from_millis(200));
        };
        // What it said last still counts. But something it has started may hold on to its output.
        let end = Instant::now() + Duration::from_secs(2);
        while (!reader.is_finished() || giving.load(Ordering::SeqCst)) && Instant::now() < end {
            thread::sleep(Duration::from_millis(20));
        }
        let _ = tell.send(Event::End(status));
    });
    Ok(Program { child, give })
}

struct Chat {
    line: Line,
    vault: Vault,
    talk: Talk<Line>,
    owner: Owner,
    mine: String,
    /// With the owner.
    room: String,
    /// Up to here the program was given everything. Nothing if the file is a new one, so that nobody
    /// knows what it was given before.
    place: Option<i64>,
    /// Up to here it is on its way to the program.
    handed: Option<i64>,
    /// An answer could not be sent in time.
    dropped: bool,
}

/// One go at everything there is to do.
enum Round {
    Done,
    /// Something did not work. Try again soon.
    Again,
    /// The server does not know this session any more.
    SignedOut,
}

/// Asks for the room with the owner, and for their name. Who is really in there is checked on its
/// own, each time. Nothing if there is no answer now.
fn look(line: &Line, me: &str, owner: &str) -> Option<(String, String)> {
    let home = line.call("GET", "/v1/home", None).1;
    let pair = |r: &&Value| {
        let ids: Vec<&str> = r["members"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str()).collect();
        r["kind"] == "direct" && ids.len() == 2 && ids.contains(&me) && ids.contains(&owner)
    };
    let room = home["rooms"].as_array()?.iter().find(pair)?["id"].as_str()?;
    let friend = home["friends"].as_array().into_iter().flatten().find(|f| f["id"] == owner);
    let name = friend.map(|f| format!("{}（@{}）", f["name"].as_str().unwrap_or_default(), f["handle"].as_str().unwrap_or_default()));
    Some((room.into(), name.unwrap_or_default()))
}

impl Chat {
    fn round(&mut self, program: Option<&Program>) -> Result<Round, Stop> {
        // The key comes from the owner's phone, never from the server.
        self.talk.device.pins = HashMap::from([(self.owner.account.clone(), self.owner.person.clone())]);
        let direct = HashMap::from([(self.room.clone(), self.owner.account.clone())]);
        // No friends: an invitation to any other room stays unanswered.
        let mut problem = match self.talk.sync(&[], &self.mine, &direct, now()) {
            Ok(p) => p,
            Err(e) => Some(trouble(e)?),
        };
        let ledger = self.vault.ledger()?;
        for fault in vault::audit::describe(&ledger) {
            eprintln!("鍵の公開台帳に、合わないところがあります: {fault}");
        }
        // Said once. They stay on record, and still count.
        let said: Vec<i64> = ledger["faults"].as_array().into_iter().flatten().filter_map(|f| f["id"].as_i64()).collect();
        self.vault.ledger_read(&said)?;
        if !self.is_alone_with_owner()? {
            eprintln!("持ち主のほかに誰かがいるかもしれないため、このトークでは何も読まず、何も送りません");
            return Ok(Round::Again);
        }
        if let Some(program) = program {
            self.hand_over(program)?;
        }
        for item in self.vault.outgoing()? {
            if item.held || item.room_id != self.room {
                eprintln!("1時間のあいだ送れなかったため、取りやめました: {}", item.id);
                self.talk.hold(&item.id)?;
                self.vault.discard(&item.id)?;
                self.dropped = true;
            } else if let Err(e) = self.talk.send(&item.id, &self.room, Some(&self.owner.account), "", &item.body) {
                problem = Some(trouble(e)?);
                // The order stays.
                break;
            }
        }
        match problem {
            None => Ok(Round::Done),
            Some(Trouble::Server(401, _)) => Ok(Round::SignedOut),
            Some(p) => {
                if !matches!(p, Trouble::Server(0, _)) {
                    eprintln!("あとでもう一度試します: {p}");
                }
                Ok(Round::Again)
            }
        }
    }

    /// Saves it. From then on it goes out sooner or later, once.
    fn answer(&mut self, text: &str) -> Result<(), Stop> {
        Ok(self.vault.queue(&new_id(), &self.room, text, now())?)
    }

    fn is_alone_with_owner(&self) -> Result<bool, Stop> {
        let people = self.talk.device.people(&self.room).map_err(Error::from)?;
        Ok(people.iter().all(|p| *p == self.owner.account || *p == self.talk.device.account))
    }

    /// Gives the program what its owner has written since the last time. If this stops halfway, it
    /// gets the last ones again, with the same ids.
    fn hand_over(&mut self, program: &Program) -> Result<(), Stop> {
        let Some(from) = self.handed else {
            // All that is there may be old. What comes from now on is not.
            if self.talk.device.is_inside(&self.room).map_err(Error::from)? {
                let last = self.vault.page(&self.room, 1)?.0.last().map_or(0, |m| m["seq"].as_i64().unwrap_or(0));
                self.handed = Some(last);
                self.given(last)?;
            }
            return Ok(());
        };
        let mut limit = 100;
        let messages = loop {
            let (page, more) = self.vault.page(&self.room, limit)?;
            if !more || page.first().is_some_and(|m| m["seq"].as_i64().unwrap_or(0) <= from) {
                break page;
            }
            limit *= 4;
        };
        for m in messages {
            let seq = m["seq"].as_i64().unwrap_or(0);
            if seq <= from {
                continue;
            }
            // What was said again later is old, and polls and plans are for people.
            let is_for_it = m["kind"] == "" && m["again"] == false && m["sender_id"] == self.owner.account.as_str();
            let line = is_for_it.then(|| json!({ "id": m["client_id"], "text": m["body"], "at": m["created_at"] }).to_string());
            // If that thread has ended, so has the program.
            let _ = program.give.send((seq, line));
            self.handed = Some(seq);
        }
        Ok(())
    }

    fn given(&mut self, place: i64) -> Result<(), Stop> {
        self.vault.keep_home(&place.to_string())?;
        self.place = Some(place);
        Ok(())
    }
}

/// What another try may mend.
fn trouble(e: Error) -> Result<Trouble, Stop> {
    match e {
        Error::Talk(t) => Ok(t),
        e => Err(e.into()),
    }
}

/// Five numbers to compare with those on the owner's screen.
fn confirmation(bot: &keys::DeviceList) -> Result<String, Stop> {
    let mark = fingerprint(&bot.account, &bot.person).map_err(|_| Stop::new("鍵を確かめられませんでした"))?;
    Ok(mark[..16].chunks(4).map(|c| format!("{:05}", u32::from_be_bytes([c[0], c[1], c[2], c[3]]) % 100_000)).collect::<Vec<_>>().join(" "))
}

/// Shows the code until somebody has added the bot.
fn find_owner(place: &mut Place, line: &Line, key: &Key) -> Result<(), Stop> {
    let code = place.kept.code.clone().ok_or(Stop::new("key.json が壊れています"))?;
    let bad = |_| Stop::new("key.json が壊れています");
    let bot = Bot::read(&code).map_err(bad)?;
    let mut greeting = line.wait_to_sign_in(key)?;
    if greeting.is_none() {
        // A link, so that a phone's camera opens the app. The secret stays behind the #, which is never sent.
        let link = format!("{}/b#{}", line.server, code.rsplit(':').next().unwrap_or_default());
        let qr = QrCode::with_error_correction_level(link.as_bytes(), EcLevel::L).map_err(|_| Stop::new("QR コードを作れませんでした"))?;
        // Dark on light, whatever the colours of the window are.
        for row in qr.render::<Dense1x2>().dark_color(Dense1x2::Dark).light_color(Dense1x2::Light).build().lines() {
            eprintln!("\x1b[30;107m{row}\x1b[0m");
        }
        eprintln!("\n上の QR コードを、iPhone のカメラか、アプリの「アカウント」→「ボット」→「ボットを追加」で読み取ってください。");
        eprintln!("読み取れないときは、次の文字を貼り付けます。追加されるまで、ほかの人に見せないでください。\n\n{code}\n");
    }
    let greeting = loop {
        if let Some(g) = greeting {
            break g;
        }
        thread::sleep(Duration::from_secs(2));
        greeting = line.wait_to_sign_in(key)?;
    };
    let owner = hex::decode(&greeting).and_then(|g| bot.meet(&g).ok()).ok_or(Stop::new("持ち主を確かめられませんでした。アプリでこのボットを削除し、フォルダーを空にしてから、もう一度始めてください"))?;
    // Its secret is of no more use, to nobody.
    (place.kept.owner, place.kept.code) = (Some(owner), None);
    place.save()
}

fn run() -> Result<u8, Stop> {
    let mut args = std::env::args().skip(1);
    let (mut folder, mut server, mut command) = (None, std::env::var("MUSUBI_SERVER").unwrap_or_else(|_| "http://127.0.0.1:8787".into()), vec![]);
    while let Some(a) = args.next() {
        match &*a {
            "--" => command = args.by_ref().collect(),
            "--server" => server = args.next().ok_or(Stop::new(USAGE))?,
            _ if folder.is_none() && !a.starts_with('-') => folder = Some(PathBuf::from(a)),
            _ => return Err(Stop::new(USAGE)),
        }
    }
    let Some(folder) = folder.filter(|_| !command.is_empty()) else { return Err(Stop::new(USAGE)) };
    let server = server.trim_end_matches('/').to_owned();
    let url: reqwest::Url = server.parse().map_err(|_| Stop::new("--server の形が正しくありません"))?;
    if url.scheme() != "https" && !(url.scheme() == "http" && ["127.0.0.1", "localhost", "[::1]"].contains(&url.host_str().unwrap_or_default())) {
        return Err(Stop::new("サーバーには https でつないでください"));
    }
    let mut place = Place::open(&folder)?;
    let key = place.device()?;
    let client = Client::builder().timeout(Duration::from_secs(30)).redirect(reqwest::redirect::Policy::none()).build().map_err(|_| Stop::new("通信を始められません"))?;
    let line = Line { server, client, token: Arc::default() };
    let is_new = place.kept.owner.is_none();
    if is_new {
        find_owner(&mut place, &line, &key)?;
    } else if line.wait_to_sign_in(&key)?.is_none() {
        return Err(deleted());
    }
    match serve(&mut place, &line, &key, &command, is_new) {
        Err(Stop::Unreadable) if place.replace_if_damaged()? => Err(Stop::new("もう一度始めてください")),
        done => done,
    }
}

/// Runs the program, and passes on what it and the owner say to each other.
fn serve(place: &mut Place, line: &Line, key: &Key, command: &[String], is_new: bool) -> Result<u8, Stop> {
    let owner = place.kept.owner.clone().ok_or(Stop::new("key.json が壊れています"))?;
    let vault = place.vault()?;
    let mut talk = Talk::begin(&place.file(), &place.vault_key()?, line.clone(), &place.kept.list.account, &place.kept.list.person, key)?;
    talk.keeps_history = false;
    let mine = serde_json::to_string(&place.kept.list).map_err(|_| Stop::new("key.json が壊れています"))?;
    let mut wait = 1;
    let (room, name) = loop {
        if let Some(found) = look(line, &place.kept.list.account, &owner.account) {
            break found;
        }
        thread::sleep(Duration::from_secs(wait));
        wait = (wait * 2).min(60);
        // It may have lost its session meanwhile.
        if line.wait_to_sign_in(key)?.is_none() {
            return Err(deleted());
        }
    };
    let known = vault.home()?.and_then(|p| p.parse().ok());
    let mut chat = Chat { line: line.clone(), vault, talk, owner, mine, room, place: known, handed: known, dropped: false };
    let (tell, events) = mpsc::channel();
    let program = start(command, &tell)?;
    if is_new {
        eprintln!("{name}さんのボットになりました。");
    }
    eprintln!("動いています。確認番号: {}", confirmation(&place.kept.list)?);
    listen(line.clone(), tell);
    let mut again: Option<u64> = Some(0);
    // What the program ended with, and when.
    let mut ended: Option<(i32, Instant)> = None;
    let mut signed_out = false;
    // When the session was lost and won back.
    let mut regained: Option<Instant> = None;
    loop {
        let first = match again {
            Some(0) => Some(Event::Bell),
            Some(s) => events.recv_timeout(Duration::from_secs(s)).ok(),
            // Even if a bell got lost.
            None => events.recv_timeout(Duration::from_secs(300)).ok(),
        };
        let before = chat.place;
        let (mut only_given, mut any) = (true, false);
        // Whatever has come together is dealt with in one go.
        for event in first.into_iter().chain(events.try_iter()) {
            any = true;
            only_given &= matches!(event, Event::Given(_));
            match event {
                Event::Bell => {}
                Event::Answer(text) => chat.answer(&text)?,
                Event::Given(place) => chat.given(place)?,
                Event::End(status) => ended = Some((status, Instant::now())),
            }
        }
        if chat.place != before && let Some(place) = chat.place {
            chat.line.call("POST", &format!("/v1/rooms/{}/read", chat.room), Some(json!({ "seq": place })));
        }
        // That alone is no reason to ask the server for anything.
        if any && only_given {
            continue;
        }
        if signed_out {
            match line.sign_in(key)? {
                SignIn::Done(_) => (signed_out, regained) = (false, Some(Instant::now())),
                SignIn::Unknown => return Err(deleted()),
                SignIn::NoAnswer => {}
            }
        }
        let result = if signed_out { Round::Again } else { chat.round(ended.is_none().then_some(&program))? };
        again = match result {
            Round::Done => None,
            Round::Again => Some(again.unwrap_or(0).max(1).saturating_mul(2).min(60)),
            // Two that use the same keys would take the session from each other forever.
            Round::SignedOut if regained.is_some_and(|r| r.elapsed() < Duration::from_secs(60)) => return Err(Stop::new("このボットは、別の場所でも動いているようです")),
            Round::SignedOut => {
                signed_out = true;
                Some(0)
            }
        };
        if let Some((status, at)) = ended {
            let left = chat.vault.outgoing()?.len();
            if left > 0 && at.elapsed() < Duration::from_secs(3600) {
                again = again.or(Some(1));
                continue;
            }
            eprintln!("コマンドが終わったので、ボットを止めます（{status}）");
            if left > 0 || chat.dropped {
                eprintln!("送れなかった返事があります");
                return Ok(1);
            }
            return Ok(status.clamp(0, 255) as u8);
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(why) => {
            eprintln!("{}", match why {
                Stop::Because(why) => why,
                Stop::Unreadable => "メッセージのファイルを読み書きできません".into(),
            });
            ExitCode::from(1)
        }
    }
}
