//! Where the people who run the service answer reports. On an address of its own, which is off
//! unless asked for. On the internet only with the company's sign-in: see company.rs. Pages without any script,
//! because what they show was written by strangers.
//!
//! Nothing here can read a chat. A report holds only what the person who sent it picked.

use axum::{
    extract::{Form, FromRequestParts, Path, Query, State as Ctx},
    http::{header, request::Parts, HeaderMap, StatusCode},
    middleware::map_response,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Router,
};
use chrono::{DateTime, FixedOffset};
use serde::Deserialize;
use crate::db::{self, from_row, Conn, Db};

use crate::{
    accounts::{hash, random},
    api::{forbidden, ApiError},
    company,
    invites::escape,
    now_ms, push, State,
};

const HOUR: i64 = 3600 * 1000;
const DAY: i64 = 24 * HOUR;
pub const SESSION_LASTS: i64 = 12 * HOUR;
const PAGE: usize = 50;
const LONGEST_NOTE: usize = 1000;

pub fn app(state: State) -> Router {
    Router::new()
        .route("/", get(list))
        .route("/login", get(login_page).post(login))
        .route("/signin", get(company::start))
        .route("/callback", get(company::callback))
        .route("/logout", post(logout))
        .route("/notice", post(notice))
        .route("/reports/{id}", get(show).post(act))
        .layer(map_response(guard))
        .with_state(state)
}

async fn guard(mut response: Response) -> Response {
    for (name, value) in [
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'"),
    ] {
        response.headers_mut().insert(name, header::HeaderValue::from_static(value));
    }
    response
}

// ---- suspension ----

/// Whether this person may reach others. While suspended they can still read, look after their
/// devices and delete their account.
pub async fn may_reach_others(db: &mut Conn, user: &str) -> Result<(), ApiError> {
    let suspended: bool = db::query_scalar("SELECT EXISTS (SELECT 1 FROM suspensions WHERE user_id = ? AND (until IS NULL OR until > ?))")
        .bind(user)
        .bind(now_ms())
        .fetch_one(db)
        .await?;
    if suspended { Err(forbidden("運営が利用を停止しているため、送信や友だちの追加はできません")) } else { Ok(()) }
}

/// Beginning anew does not end a suspension.
pub async fn carry_over(tx: &mut Conn, old: &str, new: &str) -> db::Result<()> {
    db::query("INSERT INTO suspensions (user_id, until) SELECT ?, until FROM suspensions WHERE user_id = ?").bind(new).bind(old).execute(tx).await.map(|_| ())
}

// ---- who may come in ----

/// Lets someone in and returns their key, which is not kept. None if the name is taken.
pub async fn add(state: &State, name: &str) -> db::Result<Option<String>> {
    let key = random();
    let added = db::query("INSERT OR IGNORE INTO operators (name, key_hash) VALUES (?, ?)").bind(name).bind(hash(&key)).execute(&state.db).await?;
    Ok((added.rows_affected() == 1).then_some(key))
}

/// Ends their access at once. What they did stays on record under their name.
pub async fn remove(state: &State, name: &str) -> db::Result<bool> {
    let mut tx = state.write().await?;
    let gone = db::query("DELETE FROM operators WHERE name = ?").bind(name).execute(&mut *tx).await?.rows_affected() == 1;
    db::query("DELETE FROM operator_sessions WHERE operator = ?").bind(name).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(gone)
}

pub async fn names(state: &State) -> db::Result<Vec<String>> {
    db::query_scalar("SELECT name FROM operators ORDER BY name").fetch_all(&state.db).await
}

pub struct Operator {
    name: String,
    session: String,
}

impl Operator {
    /// In every form, so that another site cannot send one in this person's name.
    fn mark(&self) -> String {
        hash(&format!("form:{}", self.session))
    }
    fn check(&self, mark: &str) -> Result<(), Oops> {
        if mark == self.mark() { Ok(()) } else { Err(Oops::Said(StatusCode::FORBIDDEN, "もう一度ページを開いてからお試しください")) }
    }
}

impl FromRequestParts<State> for Operator {
    type Rejection = Oops;
    async fn from_request_parts(parts: &mut Parts, state: &State) -> Result<Self, Oops> {
        let session = read_cookie(&parts.headers, "operator").ok_or(Oops::SignedOut)?.to_owned();
        let name: Option<String> = db::query_scalar("SELECT operator FROM operator_sessions WHERE hash = ? AND expires_at > ?")
            .bind(hash(&session))
            .bind(now_ms())
            .fetch_optional(&state.db)
            .await?;
        let name = name.ok_or(Oops::SignedOut)?;
        if !may_enter(state, &name).await? {
            return Err(Oops::SignedOut);
        }
        Ok(Self { name, session })
    }
}

/// Still, and not only when they came in.
async fn may_enter(state: &State, name: &str) -> db::Result<bool> {
    if state.company.as_ref().is_some_and(|c| c.lets_in(name)) {
        return Ok(true);
    }
    db::query_scalar("SELECT EXISTS (SELECT 1 FROM operators WHERE name = ?)").bind(name).fetch_one(&state.db).await
}

pub fn read_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let all = headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';'));
    all.filter_map(|c| c.trim().split_once('=')).find(|(n, _)| *n == name).map(|(_, value)| value)
}

/// Without TLS the browser only keeps a secure one on this very machine.
pub fn cookie(name: &str, value: &str, site: &str, lasts: i64, secure: bool) -> String {
    format!("{name}={value}; Path=/; HttpOnly; SameSite={site}; Max-Age={}{}", lasts / 1000, if secure { "; Secure" } else { "" })
}

/// A session for someone who proved who they are at the company.
pub async fn begin(state: &State, name: &str) -> db::Result<String> {
    let session = random();
    db::query("DELETE FROM operator_sessions WHERE expires_at <= ?").bind(now_ms()).execute(&state.db).await?;
    db::query("INSERT INTO operator_sessions (hash, operator, expires_at) VALUES (?, ?, ?)")
        .bind(hash(&session))
        .bind(name)
        .bind(now_ms() + SESSION_LASTS)
        .execute(&state.db)
        .await?;
    Ok(session)
}

pub enum Oops {
    SignedOut,
    Said(StatusCode, &'static str),
}

impl From<db::Error> for Oops {
    fn from(error: db::Error) -> Self {
        tracing::error!(%error, "database");
        Self::Said(StatusCode::INTERNAL_SERVER_ERROR, "サーバーで問題が起きました")
    }
}

impl IntoResponse for Oops {
    fn into_response(self) -> Response {
        match self {
            Self::SignedOut => Redirect::to("/login").into_response(),
            Self::Said(status, text) => (status, page(text, None, &format!("<h1>{text}</h1><p><a href=\"/\">通報の一覧へ</a></p>"))).into_response(),
        }
    }
}

fn login_form(state: &State, problem: &str) -> Html<String> {
    // Then nobody has a key: those are for a server that only its own network can reach.
    if state.company.is_some() {
        return page("ログイン", None, "<h1>通報の対応</h1><p><a class=\"button\" href=\"/signin\">会社のアカウントでログイン</a></p>");
    }
    page("ログイン", None, &format!(
        "<h1>通報の対応</h1>{problem}<form method=\"post\" action=\"/login\" class=\"card\"><label for=\"key\">運営者の鍵</label>\
         <input id=\"key\" name=\"key\" type=\"password\" autocomplete=\"current-password\" required autofocus><button>ログイン</button></form>"
    ))
}

async fn login_page(Ctx(state): Ctx<State>) -> Html<String> {
    login_form(&state, "")
}

#[derive(Deserialize)]
struct Login {
    key: String,
}

/// The key is long and random, so there is no use in guessing.
async fn login(Ctx(state): Ctx<State>, headers: HeaderMap, Form(input): Form<Login>) -> Result<Response, Oops> {
    if state.company.is_some() {
        return Err(Oops::Said(StatusCode::FORBIDDEN, "会社のアカウントでログインしてください"));
    }
    let session = random();
    db::query("DELETE FROM operator_sessions WHERE expires_at <= ?").bind(now_ms()).execute(&state.db).await?;
    // In turn, so that nobody who is being removed at this moment gets in after all.
    let mut tx = state.write().await?;
    let known = db::query("INSERT INTO operator_sessions (hash, operator, expires_at) SELECT ?, name, ? FROM operators WHERE key_hash = ?")
        .bind(hash(&session))
        .bind(now_ms() + SESSION_LASTS)
        .bind(hash(input.key.trim()))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    if known.rows_affected() == 0 {
        return Ok((StatusCode::FORBIDDEN, login_form(&state, "<p class=\"warn\" role=\"alert\">鍵が違います</p>")).into_response());
    }
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or_default();
    let here = ["localhost", "127.0.0.1"].contains(&host.split(':').next().unwrap_or_default());
    Ok(([(header::SET_COOKIE, cookie("operator", &session, "Strict", SESSION_LASTS, !here))], Redirect::to("/")).into_response())
}

#[derive(Deserialize)]
struct Mark {
    mark: String,
}

async fn logout(Ctx(state): Ctx<State>, me: Operator, Form(input): Form<Mark>) -> Result<Response, Oops> {
    me.check(&input.mark)?;
    db::query("DELETE FROM operator_sessions WHERE hash = ?").bind(hash(&me.session)).execute(&state.db).await?;
    Ok(Redirect::to("/login").into_response())
}

// ---- hearing of a report ----

/// Tells the phones of those who asked for it. Only that there is one: this goes past Apple and Google.
pub async fn tell(state: &State) -> db::Result<()> {
    let all: Vec<(String, String)> = db::query_as("SELECT operator, user_id FROM operator_notices").fetch_all(&state.db).await?;
    for (operator, user) in all {
        if may_enter(state, &operator).await? {
            let account = current(&mut *state.db.acquire().await?, &user).await?;
            push::warn(state, &account.id, None, "report", push::REPORT);
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct Notice {
    mark: String,
    handle: String,
}

/// Which account of the app hears of reports. None without an ID.
async fn notice(Ctx(state): Ctx<State>, me: Operator, Form(input): Form<Notice>) -> Result<Response, Oops> {
    me.check(&input.mark)?;
    let handle = input.handle.trim().trim_start_matches('@').to_lowercase();
    if handle.is_empty() {
        db::query("DELETE FROM operator_notices WHERE operator = ?").bind(&me.name).execute(&state.db).await?;
        return Ok(Redirect::to("/").into_response());
    }
    let user: Option<String> = db::query_scalar("SELECT id FROM users WHERE handle = ? AND closed_at = 0 AND kind = 'human'").bind(handle).fetch_optional(&state.db).await?;
    let user = user.ok_or(Oops::Said(StatusCode::NOT_FOUND, "その ID の人が見つかりません"))?;
    db::query("INSERT INTO operator_notices (operator, user_id) VALUES (?, ?) ON CONFLICT DO UPDATE SET user_id = excluded.user_id").bind(&me.name).bind(user).execute(&state.db).await?;
    Ok(Redirect::to("/").into_response())
}

async fn notice_form(state: &State, me: &Operator) -> db::Result<String> {
    let user: Option<String> = db::query_scalar("SELECT user_id FROM operator_notices WHERE operator = ?").bind(&me.name).fetch_optional(&state.db).await?;
    let handle = match user {
        Some(user) => current(&mut *state.db.acquire().await?, &user).await?.handle,
        None => String::new(),
    };
    let now = if handle.is_empty() { "いまは知らせません。".into() } else { format!("通報が届くと、@{} のスマホに知らせます。", escape(&handle)) };
    Ok(format!(
        "<h2>通報のお知らせ</h2><form method=\"post\" action=\"/notice\" class=\"card\"><input type=\"hidden\" name=\"mark\" value=\"{}\"><p>{now}</p>\
         <label for=\"handle\">知らせる相手の、アプリの ID（空にすると止まります）</label><input id=\"handle\" name=\"handle\" value=\"{}\" autocapitalize=\"none\" autocomplete=\"off\"><button>保存</button></form>",
        me.mark(), escape(&handle)
    ))
}

// ---- reports ----

/// Lifting a suspension does not answer a report.
pub const ANSWERED: &str = "EXISTS (SELECT 1 FROM report_actions a WHERE a.report_id = r.id AND a.kind IN ('dismiss', 'suspend'))";

#[derive(Deserialize)]
struct Which {
    #[serde(default)]
    done: bool,
    /// The last one on the page before.
    from: Option<i64>,
}

struct Line {
    n: i64,
    id: String,
    reason: String,
    created_at: i64,
    name: String,
    picked: i64,
    answer: Option<String>,
}
from_row!(Line { n, id, reason, created_at, name, picked, answer });

async fn list(Ctx(state): Ctx<State>, me: Operator, Query(which): Query<Which>) -> Result<Html<String>, Oops> {
    // Those who have waited longest come first, then again the latest answered ones.
    let (test, order) = if which.done { ("", "r.n < ? ORDER BY r.n DESC") } else { ("NOT", "r.n > ? ORDER BY r.n") };
    let mut lines: Vec<Line> = db::query_as(&format!(
        "SELECT r.n, r.id, r.reason, r.created_at, u.name, json_array_length(r.messages) AS picked,
                (SELECT kind FROM report_actions a WHERE a.report_id = r.id AND a.kind IN ('dismiss', 'suspend') ORDER BY a.id DESC LIMIT 1) AS answer
         FROM reports r JOIN users u ON u.id = r.reported WHERE {test} {ANSWERED} AND {order} LIMIT ?"
    ))
    .bind(which.from.unwrap_or(if which.done { i64::MAX } else { 0 }))
    .bind(PAGE as i64 + 1)
    .fetch_all(&state.db)
    .await?;
    let waiting: i64 = db::query_scalar(&format!("SELECT COUNT(*) FROM reports r WHERE NOT {ANSWERED}")).fetch_one(&state.db).await?;
    let more = lines.len() > PAGE;
    lines.truncate(PAGE);
    let now = now_ms();
    let rows: String = lines
        .iter()
        .map(|l| {
            let state = match l.answer.as_deref() {
                Some(kind) => format!("<span class=\"tag\">{}</span>", kind_name(kind)),
                None if now - l.created_at >= DAY => "<span class=\"tag late\">24時間を過ぎています</span>".into(),
                None => String::new(),
            };
            format!(
                "<li><a href=\"/reports/{}\"><strong><bdi>{}</bdi></strong><span>{}・メッセージ{}件</span><time>{}</time>{state}</a></li>",
                escape(&l.id), escape(&l.name), reason_name(&l.reason), l.picked, day(l.created_at)
            )
        })
        .collect();
    let body = if rows.is_empty() { format!("<p class=\"empty\">{}</p>", if which.done { "対応した通報はまだありません" } else { "対応を待っている通報はありません" }) } else { format!("<ul class=\"list\">{rows}</ul>") };
    let next = match lines.last().filter(|_| more) {
        Some(last) => format!("<p><a href=\"/?done={}&amp;from={}\">次の{PAGE}件</a></p>", which.done, last.n),
        None => String::new(),
    };
    let notice = notice_form(&state, &me).await?;
    let here = |on: bool| if on { " aria-current=\"page\"" } else { "" };
    Ok(page("通報", Some(&me), &format!(
        "<h1>通報</h1><nav class=\"tabs\"><a href=\"/\"{}>未対応 {waiting}</a><a href=\"/?done=true\"{}>対応済み</a></nav>{body}{next}{notice}",
        here(!which.done), here(which.done)
    )))
}

struct Report {
    reporter: String,
    reported: String,
    reason: String,
    messages: String,
    created_at: i64,
}
from_row!(Report { reporter, reported, reason, messages, created_at });

#[derive(Deserialize)]
struct Picked {
    body: String,
    created_at: i64,
}

async fn find(db: &Db, id: &str) -> Result<Report, Oops> {
    db::query_as("SELECT reporter, reported, reason, messages, created_at FROM reports WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(Oops::Said(StatusCode::NOT_FOUND, "通報が見つかりません"))
}

struct Account {
    id: String,
    handle: String,
    name: String,
    closed_at: i64,
}
from_row!(Account { id, handle, name, closed_at });

/// The account that this person uses now. They may have begun anew since.
async fn current(db: &mut Conn, id: &str) -> db::Result<Account> {
    db::query_as(
        "WITH RECURSIVE c(id) AS (SELECT CAST(? AS TEXT) UNION SELECT u.successor FROM users u JOIN c ON u.id = c.id WHERE u.successor IS NOT NULL)
         SELECT u.id, u.handle, u.name, u.closed_at FROM users u JOIN c ON c.id = u.id WHERE u.successor IS NULL",
    )
    .bind(id)
    .fetch_one(db)
    .await
}

/// This account and all that it was begun anew from.
const SAME_PERSON: &str = "WITH RECURSIVE same(id) AS (SELECT CAST(? AS TEXT) UNION SELECT u.id FROM users u JOIN same ON u.successor = same.id)";

struct Action {
    report_id: String,
    operator: String,
    kind: String,
    until: Option<i64>,
    note: String,
    created_at: i64,
}
from_row!(Action { report_id, operator, kind, until, note, created_at });

async fn history(db: &mut Conn, account: &str) -> db::Result<Vec<Action>> {
    db::query_as(&format!("{SAME_PERSON} SELECT report_id, operator, kind, until, note, created_at FROM report_actions WHERE subject IN (SELECT id FROM same) ORDER BY id DESC"))
        .bind(account)
        .fetch_all(db)
        .await
}

fn person(account: &Account) -> String {
    let handle = if account.closed_at > 0 { "退会済み".into() } else { format!("@{}", escape(&account.handle)) };
    format!("<bdi>{}</bdi> <small>{handle}</small>", escape(&account.name))
}

async fn show(Ctx(state): Ctx<State>, me: Operator, Path(id): Path<String>) -> Result<Html<String>, Oops> {
    let report = find(&state.db, &id).await?;
    let mut tx = state.db.acquire().await?;
    let (about, by) = (current(&mut tx, &report.reported).await?, current(&mut tx, &report.reporter).await?);
    let actions = history(&mut tx, &about.id).await?;
    let suspended: Option<Option<i64>> =
        db::query_scalar("SELECT until FROM suspensions WHERE user_id = ? AND (until IS NULL OR until > ?)").bind(&about.id).bind(now_ms()).fetch_optional(&mut *tx).await?;
    let others: Vec<(String, String, i64)> =
        db::query_as(&format!("{SAME_PERSON} SELECT id, reason, created_at FROM reports WHERE reported IN (SELECT id FROM same) AND id <> ? ORDER BY n DESC LIMIT 20"))
            .bind(&about.id)
            .bind(&id)
            .fetch_all(&mut *tx)
            .await?;
    // Others get their turn again.
    drop(tx);

    let picked: Vec<Picked> = serde_json::from_str(&report.messages).unwrap_or_default();
    let messages = if picked.is_empty() {
        "<p class=\"empty\">メッセージは選ばれていません</p>".into()
    } else {
        let all: String = picked.iter().map(|m| format!("<li><p>{}</p><time>{}</time></li>", escape(&m.body), day(m.created_at))).collect();
        format!("<ul class=\"said\">{all}</ul>")
    };
    let now = match suspended {
        Some(until) => format!("<p class=\"warn\">利用停止中（{}）</p>", until_text(until)),
        None => String::new(),
    };
    let form = decide(&me, &id, actions.len(), about.closed_at == 0, suspended.is_some());
    let log: String = actions
        .iter()
        .map(|a| {
            let what = if a.kind == "suspend" { format!("利用停止（{}）", until_text(a.until)) } else { kind_name(&a.kind).into() };
            let from = if a.report_id == id { "この通報".into() } else { format!("<a href=\"/reports/{}\">別の通報</a>", escape(&a.report_id)) };
            let note = if a.note.is_empty() { String::new() } else { format!("<p>{}</p>", escape(&a.note)) };
            format!("<li><strong>{what}</strong><small>{}・<bdi>{}</bdi>・{from}</small>{note}</li>", day(a.created_at), escape(&a.operator))
        })
        .collect();
    let log = if log.is_empty() { "<p class=\"empty\">まだありません</p>".into() } else { format!("<ul class=\"log\">{log}</ul>") };
    let others = if others.is_empty() {
        String::new()
    } else {
        let all: String = others.iter().map(|(id, reason, at)| format!("<li><a href=\"/reports/{}\">{}・{}</a></li>", escape(id), day(*at), reason_name(reason))).collect();
        format!("<h2>この人への、ほかの通報</h2><ul>{all}</ul>")
    };
    Ok(page("通報の内容", Some(&me), &format!(
        "<p><a href=\"/\">通報の一覧</a></p><h1>{reason}の通報</h1>\
         <dl><dt>通報された人</dt><dd>{about}</dd><dt>通報した人</dt><dd>{by}</dd><dt>受付</dt><dd>{at}</dd></dl>{now}\
         <h2>通報した人が選んだメッセージ</h2>{messages}\
         <p class=\"hint\">見えるのは、選ばれたものだけです。会話は暗号化されているため、相手が本当に書いたものかは、サーバーでは確かめられません。</p>\
         <h2>対応</h2>{form}<h2>この人への対応の記録</h2>{log}{others}",
        reason = reason_name(&report.reason), about = person(&about), by = person(&by), at = day(report.created_at)
    )))
}

fn decide(me: &Operator, id: &str, seen: usize, can_suspend: bool, suspended: bool) -> String {
    let choice = |value: &str, text: &str| format!("<label class=\"choice\"><input type=\"radio\" name=\"what\" value=\"{value}\" required> {text}</label>");
    let mut choices = choice("dismiss", "停止せずに対応済みにする");
    if can_suspend {
        for (value, text) in [("1", "1日の利用停止"), ("7", "7日の利用停止"), ("30", "30日の利用停止"), ("forever", "解除するまで利用停止")] {
            choices += &choice(value, text);
        }
    }
    if suspended {
        choices += &choice("lift", "利用停止を解除する");
    }
    format!(
        "<form method=\"post\" action=\"/reports/{id}\" class=\"card\"><input type=\"hidden\" name=\"mark\" value=\"{mark}\"><input type=\"hidden\" name=\"seen\" value=\"{seen}\">\
         <fieldset><legend>どうするか</legend>{choices}</fieldset>\
         <label for=\"note\">理由（利用停止と解除では必ず書く）</label><textarea id=\"note\" name=\"note\" rows=\"3\" maxlength=\"{LONGEST_NOTE}\"></textarea>\
         <p class=\"hint\">停止中は、メッセージの送信、友だちの追加、グループの作成ができません。読むことと、アカウントの削除はできます。</p><button>記録して実行</button></form>",
        id = escape(id), mark = me.mark()
    )
}

#[derive(Deserialize)]
struct Decision {
    mark: String,
    /// How many entries the record had on the page they decided from.
    seen: usize,
    what: String,
    #[serde(default)]
    note: String,
}

async fn act(Ctx(state): Ctx<State>, me: Operator, Path(id): Path<String>, Form(input): Form<Decision>) -> Result<Response, Oops> {
    me.check(&input.mark)?;
    let odd = |text| Oops::Said(StatusCode::BAD_REQUEST, text);
    let note = input.note.trim();
    if note.chars().count() > LONGEST_NOTE {
        return Err(odd("理由が長すぎます"));
    }
    let now = now_ms();
    let (kind, until) = match &*input.what {
        "dismiss" => ("dismiss", None),
        "lift" => ("lift", None),
        "forever" => ("suspend", None),
        days @ ("1" | "7" | "30") => ("suspend", days.parse::<i64>().ok().map(|d| now + d * DAY)),
        _ => return Err(odd("対応を選んでください")),
    };
    if kind != "dismiss" && note.is_empty() {
        return Err(odd("理由を書いてください"));
    }
    let report = find(&state.db, &id).await?;
    let mut tx = state.write().await?;
    let about = current(&mut tx, &report.reported).await?;
    // Also when the same form is sent twice.
    if history(&mut tx, &about.id).await?.len() != input.seen {
        return Err(Oops::Said(StatusCode::CONFLICT, "この人への対応が、先に記録されています。もう一度開いて確かめてください"));
    }
    match kind {
        "suspend" if about.closed_at > 0 => return Err(odd("この人は退会しています")),
        "suspend" => {
            db::query("INSERT INTO suspensions (user_id, until) VALUES (?, ?) ON CONFLICT DO UPDATE SET until = excluded.until").bind(&about.id).bind(until).execute(&mut *tx).await?;
        }
        "lift" => {
            let lifted = db::query("DELETE FROM suspensions WHERE user_id = ? AND (until IS NULL OR until > ?)").bind(&about.id).bind(now).execute(&mut *tx).await?;
            if lifted.rows_affected() == 0 {
                return Err(odd("この人は停止されていません"));
            }
        }
        _ => {}
    }
    db::query("INSERT INTO report_actions (report_id, subject, operator, kind, until, note, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(&about.id)
        .bind(&me.name)
        .bind(kind)
        .bind(until)
        .bind(note)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Redirect::to(&format!("/reports/{id}")).into_response())
}

// ---- words and looks ----

fn reason_name(reason: &str) -> &'static str {
    match reason {
        "spam" => "迷惑な宣伝",
        "abuse" => "いやがらせ",
        "fraud" => "詐欺",
        _ => "その他",
    }
}

fn kind_name(kind: &str) -> &'static str {
    match kind {
        "suspend" => "利用停止",
        "lift" => "停止を解除",
        _ => "停止せず",
    }
}

fn until_text(until: Option<i64>) -> String {
    until.map_or("解除するまで".into(), |at| format!("{}まで", day(at)))
}

/// In Japan. The time of a message comes from a stranger's device and may be anything.
fn day(ms: i64) -> String {
    let japan = FixedOffset::east_opt(9 * 3600).and_then(|zone| Some(DateTime::from_timestamp_millis(ms)?.with_timezone(&zone)));
    japan.map_or("時刻不明".into(), |t| t.format("%Y/%m/%d %H:%M").to_string())
}

pub fn page(title: &str, me: Option<&Operator>, body: &str) -> Html<String> {
    let bar = me.map_or(String::new(), |me| {
        format!(
            "<header><span><bdi>{}</bdi></span><form method=\"post\" action=\"/logout\"><input type=\"hidden\" name=\"mark\" value=\"{}\"><button class=\"plain\">ログアウト</button></form></header>",
            escape(&me.name), me.mark()
        )
    });
    Html(format!(
        "<!DOCTYPE html><html lang=\"ja\"><head><meta charset=\"utf-8\"><title>{title}</title>\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex\"><style>{STYLE}</style></head><body>{bar}<main>{body}</main></body></html>"
    ))
}

const STYLE: &str = "\
:root{color-scheme:light dark;--line:light-dark(#d8dce2,#3a3f47);--card:light-dark(#fff,#1d2025);--dim:light-dark(#59616c,#a5adb8);--blue:light-dark(#1769e0,#7db0ff);--red:light-dark(#b3261e,#ffb4ab)}\
*{box-sizing:border-box}body{margin:0;background:light-dark(#f4f5f7,#131518);font:16px/1.7 system-ui,sans-serif}\
header{display:flex;justify-content:flex-end;align-items:center;gap:16px;padding:10px 20px;border-bottom:1px solid var(--line)}\
main{max-width:720px;margin:0 auto;padding:24px 20px 64px}h1{font-size:24px;margin:8px 0 16px}h2{font-size:17px;margin:32px 0 10px}\
a{color:var(--blue)}small,time,.hint,.empty{color:var(--dim);font-size:14px}ul{padding:0;margin:0;list-style:none}p{margin:8px 0}\
p,strong,dd,bdi{overflow-wrap:anywhere}dl{display:grid;grid-template-columns:auto 1fr;gap:4px 20px;margin:0}dt{color:var(--dim)}dd{margin:0}\
.tabs{display:flex;gap:20px;margin-bottom:16px}.tabs a{padding:6px 0;text-decoration:none}.tabs [aria-current]{border-bottom:2px solid;font-weight:600}\
.card,.said li,.log li,.list li{background:var(--card);border:1px solid var(--line);border-radius:10px}\
.list li,.said li,.log li{margin-bottom:8px}.list a{display:flex;flex-wrap:wrap;gap:2px 14px;align-items:baseline;padding:12px 16px;color:inherit;text-decoration:none}.list time{margin-left:auto}\
.said li,.log li{padding:10px 16px}.said p,.log p{white-space:pre-wrap;unicode-bidi:isolate;margin:0}.log small{display:block}\
.tag{font-size:13px;border:1px solid var(--line);border-radius:6px;padding:0 8px}.late,.warn{color:var(--red)}.late{border-color:currentColor}.warn{font-weight:600}\
.card{padding:16px;display:grid;gap:10px}fieldset{border:0;padding:0;margin:0}legend{padding:0;font-weight:600}.choice{display:block;padding:5px 0}\
input:not([type=radio]),textarea{width:100%;font:inherit;padding:9px 12px;border:1px solid var(--line);border-radius:8px;background:transparent;color:inherit}\
button,.button{font:inherit;font-weight:600;justify-self:start;padding:9px 22px;border:0;border-radius:8px;background:#1769e0;color:#fff;cursor:pointer;text-decoration:none;display:inline-block}\
.plain{background:none;color:var(--blue);padding:0;font-weight:400}:focus-visible{outline:2px solid var(--blue);outline-offset:2px}";
