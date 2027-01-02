mod accounts;
mod api;
mod signer;
mod assist;
mod bots;
mod calls;
mod clock;
mod company;
pub mod db;
mod hub;
mod history;
mod envelopes;
mod figures;
mod files;
mod gateway;
pub mod google;
mod invites;
mod ledger;
mod links;
mod live;
mod member;
pub mod operators;
mod painter;
mod push;
mod store;
mod switches;
mod tasks;
#[cfg(target_arch = "wasm32")]
mod worker;

use std::{collections::HashMap, sync::{Arc, Mutex}, time::Duration};

use db::{Conn, Db};

pub use accounts::{phone, Sms, TrialPhone, DELETE_WAIT, RESTART_WAIT};
pub use api::app;
pub use assist::Secretary;
pub use calls::Calls;
pub use company::Company;
pub use signer::{Signer, Who};
pub use figures::Field;
pub use files::Files;
pub use member::Member;
pub use painter::Painter;
pub use switches::{Part, Switches};
pub use push::{Apns, Fcm, Push, Sent, Service, Way};

pub struct Inner {
    pub db: Db,
    pub hub: hub::Hub,
    pub tasks: tasks::Tasks,
    pub ai: Option<Secretary>,
    pub sms: Sms,
    /// A ceiling on what strangers can make us spend on text messages.
    pub sms_per_hour: i64,
    /// Whose accounts people can sign in with.
    pub signers: Vec<Signer>,
    /// Where people sign in as members of Tachyon, if that is set up.
    pub member: Option<Member>,
    /// How operators come in, if that is set up. Otherwise they have keys.
    pub company: Option<Company>,
    pub push: Push,
    pub files: Files,
    pub calls: Calls,
    pub painter: Painter,
    pub switches: Switches,
    /// Where the numbers of each day go, if that is set up.
    pub field: Option<Field>,
    /// ID searches per person in the current minute, against trying many IDs.
    pub searches: Mutex<HashMap<String, (i64, u32)>>,
    /// The same for proofs from the public record of keys, and how many are made at once.
    pub ledger_asks: Mutex<HashMap<String, (i64, u32)>>,
    pub ledger_turn: tokio::sync::Semaphore,
    /// How many questions of each person are waiting for their turn or being answered.
    pub ledger_waiting: Mutex<HashMap<String, u32>>,
    /// Where invite links point, without a trailing slash.
    pub public_url: String,
    /// Shown on the invite page. Still provisional.
    pub app_name: String,
}

#[derive(Clone)]
pub struct State(pub Arc<Inner>);

impl std::ops::Deref for State {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl State {
    /// `path`: of the file with the data, made if it is not there.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn open(path: &str, ai: Option<Secretary>, sms: Sms, signers: Vec<Signer>, push: Push) -> db::Result<Self> {
        Self::on(Conn::open(path)?, ai, sms, signers, push).await
    }

    async fn on(mut conn: Conn, ai: Option<Secretary>, sms: Sms, signers: Vec<Signer>, push: Push) -> db::Result<Self> {
        conn.run(include_str!("schema.sql"))?;
        let db = Db::new(conn);
        widen_logins(&db).await?;
        ledger::fill(&db).await?;
        let public_url = clock::setting("PUBLIC_URL").unwrap_or_else(|| "http://localhost:8787".into());
        Ok(Self(Arc::new(Inner {
            db,
            member: Member::from_settings(&public_url),
            company: Company::from_settings(),
            hub: hub::Hub::default(),
            tasks: tasks::Tasks::default(),
            ai,
            sms,
            sms_per_hour: clock::setting("SMS_PER_HOUR").and_then(|n| n.parse().ok()).unwrap_or(200),
            signers,
            push,
            files: Files::Off,
            calls: Calls::new(clock::setting),
            painter: Painter::new(clock::setting),
            switches: Switches::new(clock::setting),
            field: Field::from_settings(),
            searches: Mutex::default(),
            ledger_asks: Mutex::default(),
            ledger_waiting: Mutex::default(),
            ledger_turn: tokio::sync::Semaphore::new(ledger::ASKS_AT_ONCE),
            public_url: public_url.trim_end_matches('/').to_owned(),
            app_name: clock::setting("APP_NAME").unwrap_or_else(|| "むすび".into()),
        })))
    }

    /// Where photos are kept. Right after `open`, before anything else holds on to this.
    pub fn with_files(mut self, files: Files) -> Self {
        Arc::get_mut(&mut self.0).expect("nobody else has it yet").files = files;
        self
    }

    /// For tests. Otherwise it comes from the settings. Right after `open`, like `with_files`.
    pub fn with_member(mut self, member: Member) -> Self {
        Arc::get_mut(&mut self.0).expect("nobody else has it yet").member = Some(member);
        self
    }

    /// The same for how operators come in.
    pub fn with_company(mut self, company: Company) -> Self {
        Arc::get_mut(&mut self.0).expect("nobody else has it yet").company = Some(company);
        self
    }

    /// The same for how calls find their way. Only tests need another one than the settings say.
    pub fn with_calls(mut self, calls: Calls) -> Self {
        Arc::get_mut(&mut self.0).expect("nobody else has it yet").calls = calls;
        self
    }

    /// And for who draws stickers.
    pub fn with_painter(mut self, painter: Painter) -> Self {
        Arc::get_mut(&mut self.0).expect("nobody else has it yet").painter = painter;
        self
    }

    /// And for where the figures go.
    pub fn with_field(mut self, field: Field) -> Self {
        Arc::get_mut(&mut self.0).expect("nobody else has it yet").field = Some(field);
        self
    }

    /// And for what is stopped.
    pub fn with_switches(mut self, switches: Switches) -> Self {
        Arc::get_mut(&mut self.0).expect("nobody else has it yet").switches = switches;
        self
    }

    /// See `Db::write`.
    pub async fn write(&self) -> db::Result<db::Tx> {
        self.db.write().await
    }
}

/// Databases made before people could sign in with Google, or as members of Tachyon, refuse that kind. SQLite cannot change
/// the rule of a table, so the table is made anew.
async fn widen_logins(db: &Db) -> db::Result<()> {
    let mut tx = db.write().await?;
    let made: String = db::query_scalar("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'logins'").fetch_one(&mut *tx).await?;
    if made.contains("'tachyon'") {
        return Ok(());
    }
    tx.run(
        "CREATE TABLE logins_wide (
           kind TEXT NOT NULL CHECK (kind IN ('phone', 'apple', 'google', 'tachyon')),
           subject TEXT NOT NULL,
           user_id TEXT NOT NULL REFERENCES users(id),
           PRIMARY KEY (kind, subject),
           UNIQUE (user_id, kind)
         );
         INSERT INTO logins_wide (kind, subject, user_id) SELECT kind, subject, user_id FROM logins;
         DROP TABLE logins;
         ALTER TABLE logins_wide RENAME TO logins;",
    )?;
    tx.commit().await
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// What has to be done from time to time. One thing that fails does not keep the others from it.
async fn look(state: &State) {
    if let Err(error) = member::look_for_those_who_left(state).await {
        tracing::error!(%error, "asking Tachyon who left");
    }
    if let Err(error) = accounts::close_due(state).await {
        tracing::error!(%error, "closing accounts failed");
    }
    if let Err(error) = files::remove_of_the_gone(state).await {
        tracing::error!(%error, "removing photos failed");
    }
    if let Err(error) = figures::look(state, now_ms()).await {
        tracing::error!(%error, "sending the figures to Field");
    }
}

/// What a server does besides answering. On Cloudflare an alarm does it: see worker.rs.
#[cfg(not(target_arch = "wasm32"))]
pub fn spawn_timer(state: State) {
    tokio::spawn(async move {
        loop {
            {
                let _busy = state.tasks.begin();
                look(&state).await;
                painter::tidy(&state).await;
            }
            // Also what an earlier run of the server left undone.
            painter::start(&state).await;
            clock::sleep(Duration::from_secs(10)).await;
        }
    });
}

/// Before the server stops: hangs up, and ends what is still going on.
pub async fn wind_up(state: &State) {
    state.hub.close();
    state.tasks.done(Duration::from_secs(4)).await;
}

/// Deletes the accounts and stickers whose time has come, without waiting for the timer.
pub async fn close_now(state: &State) -> db::Result<()> {
    painter::tidy(state).await;
    accounts::close_due(state).await
}

/// For tests: all that the timer does.
pub async fn look_now(state: &State) {
    look(state).await;
}

/// For tests: counts and sends the figures, as at that time.
pub async fn figures_at(state: &State, now: i64) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    figures::look(state, now).await
}

/// For tests: what happens at the start with accounts from before the public record of keys.
pub async fn enter_all(state: &State) -> db::Result<()> {
    ledger::fill(&state.db).await
}

/// For tests: the record's sign of life, if the last one is at least this old.
pub async fn beat_after(state: &State, wait: i64) -> db::Result<()> {
    ledger::beat(&state.db, wait).await
}
