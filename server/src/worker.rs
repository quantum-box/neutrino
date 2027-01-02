//! The same server on Cloudflare. A Worker takes the requests in and hands them to the one Durable
//! Object that holds all the data and all live connections, so everything still happens in one
//! place and in one order. The operators' pages are at an address of their own, `DESK_URL`, and only
//! with the company's sign-in.
use std::{cell::RefCell, collections::HashMap, net::{IpAddr, Ipv6Addr}, rc::Rc, time::Duration};

use tokio::sync::OnceCell;
use tower_service::Service;
use tracing_subscriber::fmt::MakeWriter;
use worker::{wasm_bindgen, console_log, durable_object, event, Context, DurableObject, Env, HttpRequest, Request, Response, Result};

use crate::{app, operators, db::Conn, figures, google, painter, Apns, Fcm, Files, Push, Signer, Sms, State, Way};

thread_local! {
    static ENV: RefCell<Option<Env>> = const { RefCell::new(None) };
    static STORAGE: RefCell<Option<Rc<worker::Storage>>> = const { RefCell::new(None) };
}

/// Secrets and plain variables look the same from here.
pub fn setting(name: &str) -> Option<String> {
    ENV.with_borrow(|env| env.as_ref()?.var(name).ok().map(|v| v.to_string()))
}

/// Has `alarm` run in a moment, or as soon as the one that is running has ended.
pub async fn wake() {
    let Some(storage) = STORAGE.with_borrow(Clone::clone) else { return };
    if let Err(error) = storage.set_alarm(Duration::from_millis(100)).await {
        tracing::error!(%error, "the alarm");
    }
}

#[wasm_bindgen::prelude::wasm_bindgen(wasm_bindgen = worker::wasm_bindgen, js_sys = worker::js_sys)]
extern "C" {
    /// What `oidcTokens` in tachyon.yaml puts there.
    type Identity;
    #[wasm_bindgen(method, catch, js_name = getToken)]
    fn token(this: &Identity) -> std::result::Result<worker::js_sys::Promise, wasm_bindgen::JsValue>;
}

/// Who this Worker is, signed by Cloudflare for Tachyon. Good for a few minutes.
pub async fn identity() -> std::result::Result<String, String> {
    use wasm_bindgen::JsCast;
    let env = ENV.with_borrow(Clone::clone).ok_or("too early")?;
    let it = worker::js_sys::Reflect::get(env.as_ref(), &"IDENTITY".into()).ok().filter(|it| !it.is_undefined()).ok_or("there is no IDENTITY")?;
    let signed = async { worker::wasm_bindgen_futures::JsFuture::from(it.unchecked_ref::<Identity>().token()?).await };
    signed.await.ok().and_then(|token| token.as_string()).ok_or_else(|| "Cloudflare did not sign who we are".into())
}

struct Console(Vec<u8>);

impl std::io::Write for Console {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.extend(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        console_log!("{}", String::from_utf8_lossy(&self.0).trim_end());
    }
}

struct ToConsole;

impl MakeWriter<'_> for ToConsole {
    type Writer = Console;
    fn make_writer(&self) -> Console {
        Console(vec![])
    }
}

/// Only the first call counts. RUST_LOG is a level here, such as `trace`, and `info` without it.
fn write_log(env: &Env) {
    let level = env.var("RUST_LOG").ok().and_then(|v| v.to_string().parse().ok()).unwrap_or(tracing::Level::INFO);
    // The time is added by Cloudflare.
    let _ = tracing_subscriber::fmt().without_time().with_ansi(false).with_max_level(level).with_writer(ToConsole).try_init();
}

// ---- who asks too often ----

/// Where strangers can ask for something. The rest is for those who are signed in.
const OPEN: [&str; 16] = [
    "/v1/phone", "/v1/phone/check", "/v1/apple/nonce", "/v1/apple", "/v1/google/nonce", "/v1/google", "/v1/separate", "/v1/signup", "/v1/signin", "/v1/find", "/v1/return", "/v1/bots/nonce",
    "/v1/bots/signin", "/v1/member/start", "/callback", "/v1/member/finish",
];

/// Whose requests are counted together: an address, or for IPv6 the network that one customer gets.
fn source(address: &str) -> String {
    match address.parse() {
        Ok(IpAddr::V6(v6)) if v6.to_ipv4_mapped().is_none() => {
            let [a, b, c, d, ..] = v6.segments();
            Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0).to_string()
        }
        _ => address.to_owned(),
    }
}

/// Where a request comes from. Tachyon Cloud Apps puts a Worker of its own in front, so that
/// `cf-connecting-ip` is the address of that one. It then says the real one in a header, and proves
/// with a secret that nobody else wrote it.
fn address(request: &Request) -> Result<String> {
    let headers = request.headers();
    if let (Some(token), Some(given)) = (setting("TXCLOUD_ORIGIN_TOKEN"), headers.get("x-txcloud-origin-token")?) {
        if !token.is_empty() && token == given {
            if let Some(address) = headers.get("x-txcloud-client-ip")? {
                return Ok(address);
            }
        }
    }
    // Set by Cloudflare itself, whatever was sent.
    Ok(headers.get("cf-connecting-ip")?.unwrap_or_default())
}

/// Whether this came in at the operators' address. The Worker in front says which one it was, in the
/// same way as above.
fn is_at_desk(request: &Request) -> Result<bool> {
    let Some(desk) = setting("DESK_URL").and_then(|url| worker::Url::parse(&url).ok()) else { return Ok(false) };
    let headers = request.headers();
    let proved = matches!((setting("TXCLOUD_ORIGIN_TOKEN"), headers.get("x-txcloud-origin-token")?), (Some(token), Some(given)) if !token.is_empty() && token == given);
    let host = if proved { headers.get("x-forwarded-host")? } else { request.url()?.host_str().map(str::to_owned) };
    Ok(host.as_deref() == desk.host_str())
}

/// How many requests came from each source in this minute, to `OPEN` and in all. Many phones share
/// one address, so the numbers are far above what a household needs. Much stricter ones for each
/// phone number, person and question are in the server itself.
#[derive(Default)]
struct Counts {
    minute: u64,
    seen: HashMap<String, (u32, u32)>,
}

impl Counts {
    fn is_too_many(&mut self, minute: u64, source: String, open: bool, strangers: u32, everybody: u32) -> bool {
        if self.minute != minute {
            *self = Self { minute, seen: HashMap::new() };
        }
        let (at_open, all) = self.seen.entry(source).or_default();
        if open {
            *at_open = at_open.saturating_add(1);
            // Refused there, it does not use up what the signed-in at the same address have.
            if *at_open > strangers {
                return true;
            }
        }
        *all = all.saturating_add(1);
        *all > everybody
    }
}

fn most(name: &str, usual: u32) -> u32 {
    setting(name).and_then(|v| v.parse().ok()).unwrap_or(usual)
}

fn error(status: u16, text: &str) -> Result<Response> {
    Ok(Response::from_json(&serde_json::json!({ "error": text }))?.with_status(status))
}

#[event(fetch)]
async fn fetch(request: Request, env: Env, _: Context) -> Result<Response> {
    write_log(&env);
    let server = env.durable_object("SERVER")?.get_by_name_with_location_hint("server", "apac")?;
    match server.fetch_with_request(request).await {
        Ok(response) => Ok(response),
        Err(why) => {
            tracing::error!(%why, "the server did not answer");
            error(503, "サーバーが混み合っています。少し待ってからお試しください")
        }
    }
}

// ---- the server ----

/// How often it looks for accounts whose time has come, also while nobody uses it.
const LOOK: Duration = Duration::from_secs(10 * 60);
/// The same while there is something to draw, in case the server stops in the middle.
const LOOK_AGAIN: Duration = Duration::from_secs(60);
/// An alarm may take 15 minutes. After this it begins no other picture.
const DRAWS: Duration = Duration::from_secs(8 * 60);

#[durable_object]
pub struct Server {
    object: worker::State,
    state: OnceCell<State>,
    counts: RefCell<Counts>,
}

impl Server {
    async fn state(&self) -> Result<&State> {
        self.state.get_or_try_init(|| self.open()).await
    }

    async fn open(&self) -> Result<State> {
        let wrong = |error: Box<dyn std::error::Error>| worker::Error::from(error.to_string());
        let ai = crate::clock::setting("ANTHROPIC_API_KEY").map(anthropic::Client::new).transpose().map_err(|e| wrong(e.into()))?;
        // `fetch` makes sure that this never answers anybody but this very computer.
        let sms = if crate::clock::setting("SMS").as_deref() == Some("log") { Sms::Log } else { Sms::Off };
        let signers = Signer::all(crate::clock::setting);
        let push = way().map_err(wrong)?;
        let state = State::on(Conn::new(self.object.storage()), ai, sms, signers, Push::new(push)).await.map_err(|e| wrong(e.into()))?.with_files(files());
        STORAGE.set(Some(Rc::new(self.object.storage())));
        // The first look is soon. Each one arranges the next.
        if self.object.storage().get_alarm().await?.is_none() {
            self.object.storage().set_alarm(Duration::from_secs(1)).await?;
        }
        // It was drawing when it stopped.
        if painter::is_waiting(&state).await {
            wake().await;
        }
        Ok(state)
    }
}

/// Without a bucket, everything but photos works.
fn files() -> Files {
    match ENV.with_borrow(|env| env.as_ref().and_then(|env| env.bucket("FILES").ok())) {
        Some(bucket) => Files::Bucket(worker::send::SendWrapper::new(bucket)),
        None => {
            tracing::warn!("photos are off: no bucket is bound as FILES");
            Files::Off
        }
    }
}

fn way() -> std::result::Result<Way, Box<dyn std::error::Error>> {
    let set = crate::clock::setting;
    let apple = set("APNS_KEY").and_then(|key| match Apns::from_settings(&key, set) {
        Ok(apns) => Some(apns),
        // Here it would stop every request, and chats work without it.
        Err(error) => {
            tracing::error!(%error, "iPhones are not rung: the key for Apple's notifications cannot be used");
            None
        }
    });
    let google = set("FCM_KEY").map(|key| Fcm::new(google::HOST, &key)).transpose()?;
    Ok(if apple.is_none() && google.is_none() { Way::Off } else { Way::Real { apple, google } })
}

impl DurableObject for Server {
    fn new(object: worker::State, env: Env) -> Self {
        write_log(&env);
        ENV.set(Some(env));
        Self { object, state: OnceCell::new(), counts: RefCell::default() }
    }

    async fn fetch(&self, request: Request) -> Result<Response> {
        // Before anything else, so that saying no costs next to nothing.
        let desk = is_at_desk(&request)?;
        let path = request.path();
        let (from, open) = (source(&address(&request)?), OPEN.contains(&path.as_str()) || (desk && path == "/signin"));
        let minute = worker::Date::now().as_millis() / 60_000;
        if self.counts.borrow_mut().is_too_many(minute, from, open, most("STRANGERS", 60), most("EVERYBODY", 1500)) {
            return error(429, "短い時間に操作が続いています。1分ほど待ってからお試しください");
        }
        let state = self.state().await?.clone();
        // Codes in the log are for development. By mistake online, this answers nobody.
        let host = request.url()?.host_str().unwrap_or_default().to_owned();
        if matches!(state.sms, Sms::Log) && !["localhost", "127.0.0.1"].contains(&host.as_str()) {
            tracing::error!("SMS=log prints sign-in codes, so it only works on this computer");
            return error(503, "サーバーの設定が正しくありません");
        }
        let request: HttpRequest = request.try_into()?;
        // Without the company's sign-in there is no way in, and nothing to see.
        let mut pages = if !desk {
            app(state)
        } else if state.company.is_some() {
            operators::app(state)
        } else {
            return error(404, "このページはまだ使えません");
        };
        let Ok(response) = pages.call(request).await;
        response.try_into()
    }

    async fn alarm(&self) -> Result<Response> {
        // First the next one, so that no mistake here can end them.
        self.object.storage().set_alarm(figures::until_last_look(crate::now_ms()).map_or(LOOK, |rest| rest.min(LOOK))).await?;
        let state = self.state().await?;
        crate::look(state).await;
        painter::tidy(state).await;
        // Only in here does Cloudflare keep the server going while nobody is connected.
        if painter::is_waiting(state).await {
            self.object.storage().set_alarm(LOOK_AGAIN).await?;
            painter::work(state, DRAWS).await;
            if painter::is_waiting(state).await {
                wake().await;
            }
        }
        Response::empty()
    }
}
