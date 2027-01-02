//! How the service is doing, in numbers: how many signed up, how many use it, how many stay. They go to
//! TACHYON Field, where the company looks at all its figures. Only counts are kept and sent, never who
//! was counted. Nothing happens here unless Field is set up.
use std::time::Duration;

use chrono::DateTime;
use reqwest::StatusCode;
use serde::Serialize;

use crate::{clock, db::{self, Conn}, State};

const SECOND: i64 = 1000;
const HOUR: i64 = 3600 * SECOND;
const DAY: i64 = 24 * HOUR;
/// Days are those of Japan, which has no summer time.
const JAPAN: i64 = 9 * HOUR;
/// Who used the app today is only known until they use it tomorrow. So the last look at a day is this close to its end.
const LAST_LOOK: i64 = 15 * SECOND;
/// What can still be counted later is sent for this many days when Field is set up for the first time.
const DAYS_BEFORE: i64 = 90;
const KEPT: i64 = 60;
/// Field takes 2,000 at once.
const MOST_AT_ONCE: i64 = 1000;

/// What a figure is called in Field. Its tables pick figures by these names.
mod name {
    pub const JOINED: &str = "新しい登録";
    pub const LEFT: &str = "退会";
    pub const MEMBERS: &str = "登録している人";
    pub const ACTIVE: &str = "使った人";
    pub const ACTIVE_7: &str = "7日間に使った人";
    pub const ACTIVE_30: &str = "30日間に使った人";
    pub const WITH_FRIENDS: &str = "友だちがいる人";
    pub const MESSAGES: &str = "送られたメッセージ";
    pub const SENDERS: &str = "メッセージを送った人";
    pub const REPORTS: &str = "通報";
    pub const REPORTS_OPEN: &str = "未対応の通報";
    pub const REPORTS_LATE: &str = "24時間を過ぎた通報";
    /// After how many days, how many there were, and how many of them used the app on that day.
    pub const STAYED: [(i64, &str, &str); 3] = [(1, "翌日の対象", "翌日も使った人"), (7, "7日後の対象", "7日後も使った人"), (30, "30日後の対象", "30日後も使った人")];
}

/// Every person once, as often as they began anew: who they were first, when they came, and each of their accounts.
const PEOPLE: &str = "WITH RECURSIVE people(person, joined, id, successor, closed_at) AS (
    SELECT id, created_at, id, successor, closed_at FROM users
    WHERE kind = 'human' AND id NOT IN (SELECT successor FROM users WHERE successor IS NOT NULL)
    UNION ALL SELECT p.person, p.joined, u.id, u.successor, u.closed_at FROM people p JOIN users u ON u.id = p.successor)";

/// Where the figures go. There is no key to keep: Cloudflare signs who this server is, and Tachyon gives
/// a pass for that, which lasts a few minutes and is good for sending figures only.
pub struct Field {
    url: String,
    tenant: String,
    /// This server's ID at Tachyon Cloud Apps.
    app: String,
    /// Where the pass comes from.
    tachyon: String,
}

#[derive(Serialize)]
struct Figure {
    day: String,
    item: String,
    value: i64,
}

struct Kept(i64, String, i64);

impl db::FromRow for Kept {
    fn from_row(row: &mut db::Row) -> db::Result<Self> {
        Ok(Self(row.get("day")?, row.get("name")?, row.get("n")?))
    }
}

type Failure = Box<dyn std::error::Error + Send + Sync>;

impl Field {
    /// Nothing unless all of it is set up.
    pub fn from_settings() -> Option<Self> {
        match ["FIELD_URL", "FIELD_TENANT_ID", "TACHYON_APP_ID"].map(clock::setting) {
            [Some(url), Some(tenant), Some(app)] => Some(Self::new(&url, tenant, app, &clock::setting("TACHYON_HOST").unwrap_or_else(|| "https://api.n1.tachy.one".into()))),
            [None, None, None] => None,
            _ => {
                tracing::warn!("no figures are sent: that needs FIELD_URL, FIELD_TENANT_ID and TACHYON_APP_ID");
                None
            }
        }
    }

    pub fn new(url: &str, tenant: String, app: String, tachyon: &str) -> Self {
        Self { url: url.trim_end_matches('/').to_owned(), tenant, app, tachyon: tachyon.trim_end_matches('/').to_owned() }
    }

    async fn pass(&self) -> Result<String, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Pass {
            access_token: String,
        }
        let body = serde_json::json!({
            "appId": self.app, "operatorId": self.tenant, "environment": "production", "action": "field:RecordAppFigures",
            "subjectToken": who_we_are().await?, "ttlSeconds": 300,
        });
        let answer = asker()?.post(format!("{}/v1/auth/workload-identities/token/exchange", self.tachyon)).json(&body).timeout(Duration::from_secs(10)).send().await?;
        match answer.status() {
            StatusCode::OK => Ok(answer.json::<Pass>().await?.access_token),
            status => Err(format!("Tachyon answered {status} when asked for a pass").into()),
        }
    }

    async fn send(&self, figures: &[Figure]) -> Result<(), Failure> {
        let body = serde_json::json!({ "app": { "key": "neutrino", "name": "neutrino" }, "figures": figures });
        let ask = async {
            let request = asker()?.put(format!("{}/v1/erp/app-figures", self.url)).bearer_auth(self.pass().await?).header("x-operator-id", &self.tenant);
            Ok::<_, Failure>(request.json(&body).timeout(Duration::from_secs(10)).send().await?.status())
        };
        match clock::here(ask).await? {
            StatusCode::NO_CONTENT => Ok(()),
            status => Err(format!("Field answered {status}").into()),
        }
    }
}

/// Never follows to another address: what it carries is for the one it asks.
#[cfg(not(target_arch = "wasm32"))]
fn asker() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build()
}

/// In JavaScript, a request that is sent on to another origin loses its `authorization`.
#[cfg(target_arch = "wasm32")]
fn asker() -> reqwest::Result<reqwest::Client> {
    Ok(reqwest::Client::new())
}

/// Signed by Cloudflare, for Tachyon.
#[cfg(target_arch = "wasm32")]
async fn who_we_are() -> Result<String, Failure> {
    Ok(crate::worker::identity().await?)
}

/// Only Cloudflare signs that. Elsewhere, which is in tests, it is a setting.
#[cfg(not(target_arch = "wasm32"))]
async fn who_we_are() -> Result<String, Failure> {
    Ok(clock::setting("IDENTITY").unwrap_or_else(|| "nobody".into()))
}

fn day_of(at: i64) -> i64 {
    (at + JAPAN).div_euclid(DAY)
}

/// When a day begins.
fn start(day: i64) -> i64 {
    day * DAY - JAPAN
}

/// Whether these are two days in Japan.
pub fn is_another_day(a: i64, b: i64) -> bool {
    day_of(a) != day_of(b)
}

/// How long until the last look at this day, if that is still to come.
#[cfg(target_arch = "wasm32")]
pub fn until_last_look(now: i64) -> Option<Duration> {
    u64::try_from(start(day_of(now) + 1) - LAST_LOOK + SECOND - now).ok().filter(|ms| *ms > 0).map(Duration::from_millis)
}

/// Counts once an hour and right before midnight, and sends what Field does not have yet.
pub async fn look(state: &State, now: i64) -> Result<(), Failure> {
    let Some(field) = &state.field else { return Ok(()) };
    let mut tx = state.write().await?;
    let last: Option<i64> = db::query_scalar("SELECT at FROM figures_look").fetch_optional(&mut *tx).await?;
    let closing = start(day_of(now) + 1) - LAST_LOOK;
    if last.is_none_or(|last| now - last >= HOUR || (last < closing && closing <= now) || is_another_day(last, now)) {
        count(&mut tx, now, last).await?;
        db::query("INSERT OR REPLACE INTO figures_look (one, at) VALUES (1, ?)").bind(now).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    // Nothing waits for the database while Field is asked.
    loop {
        let new: Vec<Kept> = db::query_as("SELECT day, name, n FROM figures WHERE ready_at <= ? AND n IS NOT sent ORDER BY day, name LIMIT ?").bind(now).bind(MOST_AT_ONCE).fetch_all(&state.db).await?;
        if new.is_empty() {
            return Ok(());
        }
        let figures: Vec<Figure> = new.iter().map(|k| Figure { day: date(k.0), item: k.1.clone(), value: k.2 }).collect();
        field.send(&figures).await?;
        let mut tx = state.write().await?;
        for Kept(day, name, n) in new {
            db::query("UPDATE figures SET sent = ? WHERE day = ? AND name = ?").bind(n).bind(day).bind(name).execute(&mut *tx).await?;
        }
        tx.commit().await?;
    }
}

fn date(day: i64) -> String {
    DateTime::from_timestamp_millis(day * DAY).unwrap_or_default().date_naive().to_string()
}

/// `ready_at`: before then it is not sent.
async fn keep(db: &mut Conn, day: i64, name: &str, n: i64, ready_at: i64) -> db::Result<()> {
    db::query("INSERT INTO figures (day, name, n, ready_at) VALUES (?, ?, ?, ?) ON CONFLICT (day, name) DO UPDATE SET n = excluded.n, ready_at = excluded.ready_at")
        .bind(day).bind(name).bind(n).bind(ready_at).execute(db).await?;
    Ok(())
}

async fn count(db: &mut Conn, now: i64, last: Option<i64>) -> db::Result<()> {
    let today = day_of(now);
    // What has its own time in the data. Also the day of the last look, for what came after it.
    let oldest: Option<i64> = db::query_scalar("SELECT MIN(created_at) FROM users WHERE kind = 'human' AND created_at > 0").fetch_one(&mut *db).await?;
    let from = last.map_or(0, day_of).min(today - 1).max(today - DAYS_BEFORE).max(day_of(oldest.unwrap_or(now)));
    for day in from..=today {
        for (name, sql) in [
            (name::JOINED, format!("{PEOPLE} SELECT COUNT(*) FROM people WHERE id = person AND joined >= ? AND joined < ?")),
            (name::LEFT, format!("{PEOPLE} SELECT COUNT(*) FROM people WHERE successor IS NULL AND closed_at >= ? AND closed_at < ?")),
            (name::MESSAGES, "SELECT COUNT(*) FROM envelopes e JOIN users u ON u.id = e.sender_id WHERE e.notify = 1 AND u.kind = 'human' AND e.created_at >= ? AND e.created_at < ?".into()),
            (name::SENDERS, "SELECT COUNT(DISTINCT e.sender_id) FROM envelopes e JOIN users u ON u.id = e.sender_id WHERE e.notify = 1 AND u.kind = 'human' AND e.created_at >= ? AND e.created_at < ?".into()),
            (name::REPORTS, "SELECT COUNT(*) FROM reports WHERE created_at >= ? AND created_at < ?".into()),
        ] {
            let n = db::query_scalar(&sql).bind(start(day)).bind(start(day + 1)).fetch_one(&mut *db).await?;
            keep(db, day, name, n, 0).await?;
        }
    }
    // What is only true now.
    let members = format!("{PEOPLE} SELECT COUNT(*) FROM people WHERE successor IS NULL AND closed_at = 0");
    let n = db::query_scalar(&members).fetch_one(&mut *db).await?;
    keep(db, today, name::MEMBERS, n, 0).await?;
    let befriended = "AND EXISTS (SELECT 1 FROM friends f JOIN users o ON o.id = f.friend_id WHERE f.user_id = people.id AND f.status = 'accepted' AND o.kind = 'human' AND o.closed_at = 0)";
    let n = db::query_scalar(&format!("{members} {befriended}")).fetch_one(&mut *db).await?;
    keep(db, today, name::WITH_FRIENDS, n, 0).await?;
    let used = "EXISTS (SELECT 1 FROM devices d WHERE d.user_id = people.id AND d.active = 1 AND d.seen_at >= ?)";
    for (name, days) in [(name::ACTIVE, 1), (name::ACTIVE_7, 7), (name::ACTIVE_30, 30)] {
        let n = db::query_scalar(&format!("{PEOPLE} SELECT COUNT(DISTINCT person) FROM people WHERE {used}")).bind(start(today + 1 - days)).fetch_one(&mut *db).await?;
        keep(db, today, name, n, 0).await?;
    }
    for (name, before) in [(name::REPORTS_OPEN, now), (name::REPORTS_LATE, now - DAY)] {
        let n = db::query_scalar(&format!("SELECT COUNT(*) FROM reports r WHERE NOT {} AND r.created_at <= ?", crate::operators::ANSWERED)).bind(before).fetch_one(&mut *db).await?;
        keep(db, today, name, n, 0).await?;
    }
    // Who came back today belongs to the day on which they signed up, and is told when today is over.
    for (days, all, stayed) in name::STAYED {
        let day = today - days;
        if day < day_of(oldest.unwrap_or(now)) {
            continue;
        }
        let came = format!("{PEOPLE} SELECT COUNT(DISTINCT person) FROM people WHERE joined >= ? AND joined < ?");
        let n = db::query_scalar(&came).bind(start(day)).bind(start(day + 1)).fetch_one(&mut *db).await?;
        keep(db, day, all, n, start(today + 1)).await?;
        let n = db::query_scalar(&format!("{came} AND {used}")).bind(start(day)).bind(start(day + 1)).bind(start(today)).fetch_one(&mut *db).await?;
        keep(db, day, stayed, n, start(today + 1)).await?;
    }
    db::query("DELETE FROM figures WHERE day < ? AND n IS sent").bind(today - KEPT).execute(db).await?;
    Ok(())
}
