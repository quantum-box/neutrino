//! The same server on Cloudflare. A Worker takes the requests in and hands them to the one Durable
//! Object that holds all the data and all live connections, so everything still happens in one
//! place and in one order. The operators' pages are not served here: they must not be on the
//! address that the apps use.
use std::{cell::RefCell, net::{IpAddr, Ipv6Addr}, time::Duration};

use tokio::sync::OnceCell;
use tower_service::Service;
use tracing_subscriber::fmt::MakeWriter;
use worker::{wasm_bindgen, console_log, durable_object, event, Context, DurableObject, Env, HttpRequest, Request, Response, Result};

use crate::{accounts, app, db::Conn, google, Apns, Apple, Fcm, Files, Push, Sms, State, Way};

thread_local! {
    static ENV: RefCell<Option<Env>> = const { RefCell::new(None) };
}

/// Secrets and plain variables look the same from here.
pub fn setting(name: &str) -> Option<String> {
    ENV.with_borrow(|env| env.as_ref()?.var(name).ok().map(|v| v.to_string()))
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

// ---- in front ----

/// Where strangers can ask for something. The rest is for those who are signed in.
const OPEN: [&str; 11] = [
    "/v1/phone", "/v1/phone/check", "/v1/apple/nonce", "/v1/apple", "/v1/separate", "/v1/signup", "/v1/signin", "/v1/find", "/v1/return", "/v1/bots/nonce",
    "/v1/bots/signin",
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

/// Counted before the object is woken, by the place of Cloudflare that the request comes in at.
/// Many phones share one address, so the numbers are far above what a household needs.
async fn is_too_many(request: &Request, env: &Env) -> Result<bool> {
    // Set by Cloudflare itself, whatever was sent.
    let from = source(&request.headers().get("cf-connecting-ip")?.unwrap_or_default());
    if OPEN.contains(&request.path().as_str()) && !env.rate_limiter("STRANGERS")?.limit(from.clone()).await?.success {
        return Ok(true);
    }
    Ok(!env.rate_limiter("EVERYBODY")?.limit(from).await?.success)
}

fn error(status: u16, text: &str) -> Result<Response> {
    Ok(Response::from_json(&serde_json::json!({ "error": text }))?.with_status(status))
}

#[event(fetch)]
async fn fetch(request: Request, env: Env, _: Context) -> Result<Response> {
    write_log(&env);
    if is_too_many(&request, &env).await? {
        return error(429, "短い時間に操作が続いています。1分ほど待ってからお試しください");
    }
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

#[durable_object]
pub struct Server {
    object: worker::State,
    state: OnceCell<State>,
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
        let apple = crate::clock::setting("APPLE_BUNDLE_ID").map(Apple::new);
        let push = way().map_err(wrong)?;
        let state = State::on(Conn::new(self.object.storage()), ai, sms, apple, Push::new(push)).await.map_err(|e| wrong(e.into()))?.with_files(files());
        // The first look is soon. Each one arranges the next.
        if self.object.storage().get_alarm().await?.is_none() {
            self.object.storage().set_alarm(Duration::from_secs(1)).await?;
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
    let need = |name: &str| set(name).ok_or(format!("the key for notifications also needs {name}"));
    let apple = match set("APNS_KEY") {
        Some(key) => {
            let host = set("APNS_HOST").unwrap_or_else(|| "https://api.sandbox.push.apple.com".into());
            Some(Apns::new(&host, &need("APNS_TOPIC")?, &need("APNS_KEY_ID")?, &need("APNS_TEAM_ID")?, &key)?)
        }
        None => None,
    };
    let google = set("FCM_KEY").map(|key| Fcm::new(google::HOST, &key)).transpose()?;
    Ok(if apple.is_none() && google.is_none() { Way::Off } else { Way::Real { apple, google } })
}

impl DurableObject for Server {
    fn new(object: worker::State, env: Env) -> Self {
        write_log(&env);
        ENV.set(Some(env));
        Self { object, state: OnceCell::new() }
    }

    async fn fetch(&self, request: Request) -> Result<Response> {
        let state = self.state().await?.clone();
        // Codes in the log are for development. By mistake online, this answers nobody.
        let host = request.url()?.host_str().unwrap_or_default().to_owned();
        if matches!(state.sms, Sms::Log) && !["localhost", "127.0.0.1"].contains(&host.as_str()) {
            tracing::error!("SMS=log prints sign-in codes, so it only works on this computer");
            return error(503, "サーバーの設定が正しくありません");
        }
        let request: HttpRequest = request.try_into()?;
        let Ok(response) = app(state).call(request).await;
        response.try_into()
    }

    async fn alarm(&self) -> Result<Response> {
        // First the next one, so that no mistake here can end them.
        self.object.storage().set_alarm(LOOK).await?;
        if let Err(error) = accounts::close_due(self.state().await?).await {
            tracing::error!(%error, "closing accounts failed");
        }
        Response::empty()
    }
}
