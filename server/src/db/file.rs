//! A file, by way of the SQLite that is built into this program.
use std::{ops::{Deref, DerefMut}, time::Duration};

use rusqlite::{params_from_iter, types::{ToSqlOutput, ValueRef}, Connection, ToSql};
use tokio::sync::OwnedMutexGuard;

use super::{Error, Result, Row, Value};

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.to_string())
    }
}

impl ToSql for Value {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed(match self {
            Value::Null => ValueRef::Null,
            Value::Int(n) => ValueRef::Integer(*n),
            Value::Real(n) => ValueRef::Real(*n),
            Value::Text(text) => ValueRef::Text(text.as_bytes()),
            Value::Blob(bytes) => ValueRef::Blob(bytes),
        }))
    }
}

pub struct Conn(Connection);

impl Conn {
    pub fn open(path: &str) -> Result<Self> {
        let db = Connection::open(path)?;
        // Another program may be looking into the file, such as `chat-server operator`.
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA synchronous = FULL;")?;
        Ok(Self(db))
    }

    pub fn run(&mut self, statements: &str) -> Result<()> {
        Ok(self.0.execute_batch(statements)?)
    }

    pub(super) fn ask(&mut self, sql: &str, values: Vec<Value>) -> Result<Vec<Row>> {
        let mut statement = self.0.prepare_cached(sql)?;
        let columns: std::sync::Arc<[String]> = statement.column_names().into_iter().map(str::to_owned).collect();
        let mut rows = statement.query(params_from_iter(values))?;
        let mut all = vec![];
        while let Some(row) = rows.next()? {
            let values = (0..columns.len()).map(|i| {
                Ok(match row.get_ref(i)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(n) => Value::Int(n),
                    ValueRef::Real(n) => Value::Real(n),
                    ValueRef::Text(text) => Value::Text(std::str::from_utf8(text).map_err(|_| Error::Unexpected("not a text"))?.into()),
                    ValueRef::Blob(bytes) => Value::Blob(bytes.into()),
                })
            });
            all.push(Row { values: values.collect::<Result<_>>()?, columns: columns.clone() });
        }
        Ok(all)
    }

    pub(super) fn tell(&mut self, sql: &str, values: Vec<Value>) -> Result<u64> {
        Ok(self.0.prepare_cached(sql)?.execute(params_from_iter(values))? as u64)
    }
}

pub struct Tx(OwnedMutexGuard<Conn>);

impl Tx {
    pub(super) async fn begin(mut conn: OwnedMutexGuard<Conn>) -> Result<Self> {
        conn.run("BEGIN IMMEDIATE")?;
        Ok(Self(conn))
    }

    pub async fn commit(mut self) -> Result<()> {
        // Should this fail, dropping it takes everything back.
        self.0.run("COMMIT")
    }
}

impl Drop for Tx {
    fn drop(&mut self) {
        if !self.0.0.is_autocommit() {
            if let Err(error) = self.0.run("ROLLBACK") {
                tracing::error!(%error, "taking back a transaction");
            }
        }
    }
}

impl Deref for Tx {
    type Target = Conn;
    fn deref(&self) -> &Conn {
        &self.0
    }
}

impl DerefMut for Tx {
    fn deref_mut(&mut self) -> &mut Conn {
        &mut self.0
    }
}
