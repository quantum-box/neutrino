//! The storage of a Durable Object. Of each object there is only one in the world, and the storage
//! belongs to it alone.
use std::{ops::{Deref, DerefMut}, sync::Arc};

use tokio::sync::{oneshot, OwnedMutexGuard};
use worker::{send::SendFuture, wasm_bindgen_futures::spawn_local, SqlStorageValue, Storage};

use super::{Error, Result, Row, Value};

impl From<worker::Error> for Error {
    fn from(error: worker::Error) -> Self {
        Self::Database(error.to_string())
    }
}

/// JavaScript has no whole numbers beyond this. Here they only stand for "no limit".
const MOST: i64 = (1 << 53) - 1;

impl From<Value> for SqlStorageValue {
    fn from(value: Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Int(n) => Self::Integer(n.clamp(-MOST, MOST)),
            Value::Real(n) => Self::Float(n),
            Value::Text(text) => Self::String(text),
            Value::Blob(bytes) => Self::Blob(bytes),
        }
    }
}

pub struct Conn(Arc<Storage>);

// There is only one thread.
unsafe impl Send for Conn {}
unsafe impl Sync for Conn {}

impl Conn {
    pub fn new(storage: Storage) -> Self {
        Self(Arc::new(storage))
    }

    pub fn run(&mut self, statements: &str) -> Result<()> {
        self.0.sql().exec(statements, None)?;
        Ok(())
    }

    pub(super) fn ask(&mut self, sql: &str, values: Vec<Value>) -> Result<Vec<Row>> {
        let found = self.0.sql().exec(sql, values.into_iter().map(Into::into).collect::<Vec<_>>())?;
        let columns: Arc<[String]> = found.column_names().into();
        found
            .raw()
            .map(|row| {
                let values = row?.into_iter().map(|value| match value {
                    SqlStorageValue::Null => Value::Null,
                    SqlStorageValue::Boolean(b) => Value::Int(b.into()),
                    SqlStorageValue::Integer(n) => Value::Int(n),
                    SqlStorageValue::Float(n) => Value::Real(n),
                    SqlStorageValue::String(text) => Value::Text(text),
                    SqlStorageValue::Blob(bytes) => Value::Blob(bytes),
                });
                Ok(Row { values: values.collect(), columns: columns.clone() })
            })
            .collect()
    }

    pub(super) fn tell(&mut self, sql: &str, values: Vec<Value>) -> Result<u64> {
        self.0.sql().exec(sql, values.into_iter().map(Into::into).collect::<Vec<_>>())?;
        // What the cursor counts includes the entries of indexes.
        match self.ask("SELECT changes()", vec![])?.pop().and_then(|mut row| row.values.pop()) {
            Some(Value::Int(n)) => Ok(n as u64),
            Some(Value::Real(n)) => Ok(n as u64),
            _ => Err(Error::Unexpected("no number of changes")),
        }
    }
}

/// The storage only offers transactions that last as long as a function runs. So that function
/// waits until this is committed or dropped. Nobody else gets a turn before it has ended.
pub struct Tx {
    conn: Conn,
    /// Dropped without a word, it takes everything back.
    end: Option<oneshot::Sender<()>>,
    over: oneshot::Receiver<worker::Result<()>>,
}

impl Tx {
    pub(super) async fn begin(conn: OwnedMutexGuard<Conn>) -> Result<Self> {
        let storage = conn.0.clone();
        let (started, has_started) = oneshot::channel();
        let (end, ended) = oneshot::channel::<()>();
        let (tell, over) = oneshot::channel();
        spawn_local(async move {
            let done = conn
                .0
                .transaction(move |_| async move {
                    let _ = started.send(());
                    ended.await.map_err(|_| worker::Error::from("not committed"))
                })
                .await;
            drop(conn);
            let _ = tell.send(done);
        });
        SendFuture::new(has_started).await.map_err(|_| Error::Unexpected("the transaction did not begin"))?;
        Ok(Self { conn: Conn(storage), end: Some(end), over })
    }

    pub async fn commit(mut self) -> Result<()> {
        if let Some(end) = self.end.take() {
            let _ = end.send(());
        }
        (&mut self.over).await.map_err(|_| Error::Unexpected("the transaction was lost"))??;
        Ok(())
    }
}

impl Deref for Tx {
    type Target = Conn;
    fn deref(&self) -> &Conn {
        &self.conn
    }
}

impl DerefMut for Tx {
    fn deref_mut(&mut self) -> &mut Conn {
        &mut self.conn
    }
}
