//! The server's data, in one SQLite database that nobody else writes to: a file on a computer of
//! one's own, or the storage of a Durable Object on Cloudflare. Both are used in the same way, one
//! at a time, so that what the tests show about one holds for the other.
use std::{future::Future, sync::Arc};

use tokio::sync::{Mutex, OwnedMutexGuard};

#[cfg(not(target_arch = "wasm32"))]
#[path = "file.rs"]
mod place;
#[cfg(target_arch = "wasm32")]
#[path = "object.rs"]
mod place;

pub use place::{Conn, Tx};

#[derive(Debug)]
pub enum Error {
    Database(String),
    /// Not what the code expects to find there.
    Unexpected(&'static str),
    RowNotFound,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Database(text) => write!(f, "{text}"),
            Self::Unexpected(what) => write!(f, "unexpected: {what}"),
            Self::RowNotFound => write!(f, "no such row"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// All that reads or writes waits for its turn here. Whoever holds a `Tx` or what `acquire` gives
/// must therefore not use this in the meantime: it would wait for itself.
#[derive(Clone)]
pub struct Db(Arc<Mutex<Conn>>);

impl Db {
    pub fn new(conn: Conn) -> Self {
        Self(Arc::new(Mutex::new(conn)))
    }

    /// For several questions about one moment.
    pub async fn acquire(&self) -> Result<OwnedMutexGuard<Conn>> {
        Ok(self.0.clone().lock_owned().await)
    }

    /// Begins a transaction. What it reads still holds when it acts on it. Ends without a trace
    /// unless it is committed.
    pub async fn write(&self) -> Result<Tx> {
        Tx::begin(self.acquire().await?).await
    }
}

// ---- values ----

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

macro_rules! into_value {
    ($($from:ty, $v:ident => $to:expr;)*) => { $(impl From<$from> for Value { fn from($v: $from) -> Self { $to } })* };
}

into_value! {
    i64, v => Self::Int(v);
    i32, v => Self::Int(v.into());
    u32, v => Self::Int(v.into());
    bool, v => Self::Int(v.into());
    String, v => Self::Text(v);
    &String, v => Self::Text(v.clone());
    &str, v => Self::Text(v.into());
    &&str, v => Self::Text((*v).into());
    Vec<u8>, v => Self::Blob(v);
    &Vec<u8>, v => Self::Blob(v.clone());
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map_or(Self::Null, Into::into)
    }
}

impl<'a, T> From<&'a Option<T>> for Value
where
    &'a T: Into<Value>,
{
    fn from(v: &'a Option<T>) -> Self {
        v.as_ref().map_or(Self::Null, Into::into)
    }
}

pub trait FromValue: Sized {
    fn from_value(value: Value) -> Result<Self>;
}

impl FromValue for i64 {
    fn from_value(value: Value) -> Result<Self> {
        match value {
            Value::Int(n) => Ok(n),
            // JavaScript knows no other numbers.
            Value::Real(n) if n.fract() == 0.0 => Ok(n as i64),
            _ => Err(Error::Unexpected("not a number")),
        }
    }
}

impl FromValue for bool {
    fn from_value(value: Value) -> Result<Self> {
        i64::from_value(value).map(|n| n != 0)
    }
}

impl FromValue for String {
    fn from_value(value: Value) -> Result<Self> {
        if let Value::Text(text) = value { Ok(text) } else { Err(Error::Unexpected("not a text")) }
    }
}

impl FromValue for Vec<u8> {
    fn from_value(value: Value) -> Result<Self> {
        if let Value::Blob(bytes) = value { Ok(bytes) } else { Err(Error::Unexpected("not bytes")) }
    }
}

impl<T: FromValue> FromValue for Option<T> {
    fn from_value(value: Value) -> Result<Self> {
        if value == Value::Null { Ok(None) } else { T::from_value(value).map(Some) }
    }
}

pub struct Row {
    pub(crate) columns: Arc<[String]>,
    pub(crate) values: Vec<Value>,
}

impl Row {
    pub fn get<T: FromValue>(&mut self, name: &str) -> Result<T> {
        let at = self.columns.iter().position(|c| c == name).ok_or(Error::Unexpected("no such column"))?;
        self.at(at)
    }

    fn at<T: FromValue>(&mut self, at: usize) -> Result<T> {
        T::from_value(std::mem::replace(self.values.get_mut(at).ok_or(Error::Unexpected("too few columns"))?, Value::Null))
    }
}

pub trait FromRow: Sized {
    fn from_row(row: &mut Row) -> Result<Self>;
}

macro_rules! tuples {
    ($(($($t:ident $n:tt),+))*) => { $(impl<$($t: FromValue),+> FromRow for ($($t,)+) {
        fn from_row(row: &mut Row) -> Result<Self> { Ok(($(row.at::<$t>($n)?,)+)) }
    })* };
}

tuples! { (A 0, B 1) (A 0, B 1, C 2) (A 0, B 1, C 2, D 3) (A 0, B 1, C 2, D 3, E 4) (A 0, B 1, C 2, D 3, E 4, F 5) }

/// Fills a struct from columns with the names of its fields.
macro_rules! from_row {
    ($name:ty { $($field:ident),+ }) => {
        impl $crate::db::FromRow for $name {
            fn from_row(row: &mut $crate::db::Row) -> $crate::db::Result<Self> { Ok(Self { $($field: row.get(stringify!($field))?),+ }) }
        }
    };
}
pub(crate) use from_row;

// ---- queries ----

/// Something to ask: a `Db`, for this one question, or a connection.
pub trait Executor: Send {
    fn rows(self, sql: &str, values: Vec<Value>) -> impl Future<Output = Result<Vec<Row>>> + Send;
    fn change(self, sql: &str, values: Vec<Value>) -> impl Future<Output = Result<u64>> + Send;
}

impl Executor for &mut Conn {
    async fn rows(self, sql: &str, values: Vec<Value>) -> Result<Vec<Row>> {
        self.ask(sql, values)
    }
    async fn change(self, sql: &str, values: Vec<Value>) -> Result<u64> {
        self.tell(sql, values)
    }
}

impl Executor for &Db {
    async fn rows(self, sql: &str, values: Vec<Value>) -> Result<Vec<Row>> {
        self.0.lock().await.ask(sql, values)
    }
    async fn change(self, sql: &str, values: Vec<Value>) -> Result<u64> {
        self.0.lock().await.tell(sql, values)
    }
}

pub struct Query<'q, T> {
    sql: &'q str,
    values: Vec<Value>,
    read: fn(&mut Row) -> Result<T>,
}

pub fn query(sql: &str) -> Query<'_, ()> {
    Query { sql, values: vec![], read: |_| Ok(()) }
}

pub fn query_as<T: FromRow>(sql: &str) -> Query<'_, T> {
    Query { sql, values: vec![], read: T::from_row }
}

/// Only the first column.
pub fn query_scalar<T: FromValue>(sql: &str) -> Query<'_, T> {
    Query { sql, values: vec![], read: |row| row.at(0) }
}

pub struct Done(u64);

impl Done {
    pub fn rows_affected(&self) -> u64 {
        self.0
    }
}

impl<T> Query<'_, T> {
    pub fn bind(mut self, value: impl Into<Value>) -> Self {
        self.values.push(value.into());
        self
    }

    pub async fn execute(self, on: impl Executor) -> Result<Done> {
        tracing::trace!(sql = self.sql, "changes");
        on.change(self.sql, self.values).await.map(Done)
    }

    pub async fn fetch_all(self, on: impl Executor) -> Result<Vec<T>> {
        // Never the values, which belong to people.
        tracing::trace!(sql = self.sql, "asks");
        on.rows(self.sql, self.values).await?.iter_mut().map(self.read).collect()
    }

    pub async fn fetch_optional(self, on: impl Executor) -> Result<Option<T>> {
        tracing::trace!(sql = self.sql, "asks");
        on.rows(self.sql, self.values).await?.first_mut().map(self.read).transpose()
    }

    pub async fn fetch_one(self, on: impl Executor) -> Result<T> {
        self.fetch_optional(on).await?.ok_or(Error::RowNotFound)
    }
}
