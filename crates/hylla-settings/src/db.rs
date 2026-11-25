//! How this crate reaches SQLite: one write connection per handle, one
//! operation at a time on it, through the seam every Hylla database shares
//! ([`hylla_sqlite::Conn`]). A file handle in WAL also keeps a query-only
//! reader, with its own turn order, for the reads named to it.
//!
//! 1. A single statement takes one turn: [`Connection::execute`],
//!    [`Connection::query`], [`Connection::read`]. The rows of a query leave
//!    the turn with it, detached, so no cursor outlives the turn.
//! 2. Anything that must be one transaction is ONE closure handed to
//!    [`Connection::with_conn`]. The closure cannot await, so a transaction
//!    cannot span a yield, and two callers of one handle can never have a
//!    transaction open at once.
//! 3. Inside a turn a statement runs on the driver's own connection or
//!    transaction, and [`Query`] reads its rows the same detached way.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rusqlite::types::FromSql;

pub(crate) use hylla_sqlite::Fault as Error;
pub(crate) use rusqlite::types::Value;
pub(crate) use rusqlite::{Transaction, TransactionBehavior};

use crate::SettingsError;
use hylla_sqlite::admission::{OperationPermit, RootAdmission};

/// One value bound to a statement.
pub(crate) trait IntoValue {
    fn into_value(self) -> Value;
}

impl IntoValue for Value {
    fn into_value(self) -> Value {
        self
    }
}

impl IntoValue for String {
    fn into_value(self) -> Value {
        Value::Text(self)
    }
}

impl IntoValue for &String {
    fn into_value(self) -> Value {
        Value::Text(self.clone())
    }
}

impl IntoValue for &str {
    fn into_value(self) -> Value {
        Value::Text(self.to_owned())
    }
}

impl IntoValue for i64 {
    fn into_value(self) -> Value {
        Value::Integer(self)
    }
}

impl IntoValue for i32 {
    fn into_value(self) -> Value {
        Value::Integer(i64::from(self))
    }
}

impl IntoValue for u32 {
    fn into_value(self) -> Value {
        Value::Integer(i64::from(self))
    }
}

impl IntoValue for bool {
    fn into_value(self) -> Value {
        Value::Integer(i64::from(self))
    }
}

impl<T: IntoValue> IntoValue for Option<T> {
    fn into_value(self) -> Value {
        self.map_or(Value::Null, IntoValue::into_value)
    }
}

/// The values bound to one statement, in `?1..?n` order.
///
/// Owned, because a statement that takes its own turn crosses to another
/// thread and cannot borrow from its caller.
pub(crate) trait IntoParams {
    fn into_values(self) -> Vec<Value>;
}

impl IntoParams for () {
    fn into_values(self) -> Vec<Value> {
        Vec::new()
    }
}

impl IntoParams for Vec<Value> {
    fn into_values(self) -> Vec<Value> {
        self
    }
}

impl<T: IntoValue, const N: usize> IntoParams for [T; N] {
    fn into_values(self) -> Vec<Value> {
        self.into_iter().map(IntoValue::into_value).collect()
    }
}

macro_rules! tuple_params {
    ($($name:ident),+) => {
        impl<$($name: IntoValue),+> IntoParams for ($($name,)+) {
            #[allow(non_snake_case)]
            fn into_values(self) -> Vec<Value> {
                let ($($name,)+) = self;
                vec![$($name.into_value()),+]
            }
        }
    };
}

tuple_params!(A);
tuple_params!(A, B);
tuple_params!(A, B, C);
tuple_params!(A, B, C, D);
tuple_params!(A, B, C, D, E);
tuple_params!(A, B, C, D, E, F);
tuple_params!(A, B, C, D, E, F, G);
tuple_params!(A, B, C, D, E, F, G, H);

/// One row, detached from the statement that produced it.
#[derive(Debug, Clone)]
pub(crate) struct Row {
    values: Vec<Value>,
    /// The statement's column names, for a test that locks a positional read
    /// against the names the statement really projected.
    #[cfg(test)]
    columns: std::sync::Arc<[String]>,
}

impl Row {
    /// The name the statement gave column `index`.
    #[cfg(test)]
    pub(crate) fn column_name(&self, index: usize) -> Option<&str> {
        self.columns.get(index).map(String::as_str)
    }

    /// How many columns the statement projected.
    #[cfg(test)]
    pub(crate) fn column_count(&self) -> usize {
        self.values.len()
    }

    /// Column `index` as `T`.
    ///
    /// # Errors
    /// The driver's own refusal when the row has no such column or the stored
    /// value is not a `T`.
    pub(crate) fn get<T: FromSql>(&self, index: usize) -> rusqlite::Result<T> {
        let value = self
            .values
            .get(index)
            .ok_or(rusqlite::Error::InvalidColumnIndex(index))?;
        T::column_result(rusqlite::types::ValueRef::from(value)).map_err(|source| {
            rusqlite::Error::FromSqlConversionFailure(index, value.data_type(), Box::new(source))
        })
    }
}

/// Every row one statement produced, oldest first.
#[derive(Debug)]
pub(crate) struct Rows {
    fetched: VecDeque<Row>,
}

impl Iterator for Rows {
    type Item = Row;

    fn next(&mut self) -> Option<Row> {
        self.fetched.pop_front()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.fetched.len(), Some(self.fetched.len()))
    }
}

impl ExactSizeIterator for Rows {}

/// Reads a statement's rows inside a turn, stepping it to its end.
///
/// A statement stepped to its end holds no lock and no cursor afterwards, so
/// the next statement on the connection can never meet this one's.
pub(crate) trait Query {
    /// Runs `sql` and hands back every row it produced.
    ///
    /// # Errors
    /// The driver's refusal of the statement or of any step.
    fn query(&self, sql: &str, params: impl IntoParams) -> rusqlite::Result<Rows>;

    /// Runs one statement that returns no rows and answers how many rows it
    /// changed.
    ///
    /// # Errors
    /// The driver's refusal of the statement.
    fn run(&self, sql: &str, params: impl IntoParams) -> rusqlite::Result<u64>;
}

impl Query for rusqlite::Connection {
    fn query(&self, sql: &str, params: impl IntoParams) -> rusqlite::Result<Rows> {
        let mut statement = self.prepare(sql)?;
        let columns = statement.column_count();
        #[cfg(test)]
        let names: std::sync::Arc<[String]> = statement.column_names().map(str::to_owned).collect();
        let mut rows = statement.query(rusqlite::params_from_iter(params.into_values()))?;
        let mut fetched = VecDeque::new();
        while let Some(row) = rows.next()? {
            let values = (0..columns)
                .map(|index| row.get::<_, Value>(index))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            fetched.push_back(Row {
                values,
                #[cfg(test)]
                columns: std::sync::Arc::clone(&names),
            });
        }
        Ok(Rows { fetched })
    }

    fn run(&self, sql: &str, params: impl IntoParams) -> rusqlite::Result<u64> {
        let changed = self.execute(sql, rusqlite::params_from_iter(params.into_values()))?;
        Ok(changed as u64)
    }
}

/// A failure carried out of a turn. Private, so the seam's fault type never
/// becomes part of a public error's contract through a `From`.
struct Turn<E>(E);

impl<E: From<SettingsError>> From<Error> for Turn<E> {
    fn from(fault: Error) -> Self {
        Self(E::from(SettingsError::from_fault(fault)))
    }
}

/// One handle's connection. Clones share the connection and its turn order.
#[derive(Clone)]
pub(crate) struct Connection {
    seam: hylla_sqlite::Conn,
    /// A query-only connection to the same file, for pure reads. A write
    /// waiting out a rival's lock holds `seam`'s turn for the whole wait, and
    /// in WAL a read on another connection needs no lock that write holds, so
    /// reads here answer at once instead of queueing behind it.
    reader: Option<hylla_sqlite::Conn>,
    queries: Arc<AtomicU64>,
    opening_permit: Option<OperationPermit>,
    admission_root: Option<RootAdmission>,
}

/// The flags of an open that never makes the file: the driver's own flags for a plain open,
/// less the one that creates.
fn existing_flags() -> rusqlite::OpenFlags {
    let mut flags = rusqlite::OpenFlags::default();
    flags.remove(rusqlite::OpenFlags::SQLITE_OPEN_CREATE);
    flags
}

impl Connection {
    pub(crate) fn publication_seam(&self) -> &hylla_sqlite::Conn {
        &self.seam
    }

    /// Opens the database file at `path` and never makes it: a file that is not there is the
    /// driver's refusal, and nothing is left at `path`.
    ///
    /// # Errors
    /// The driver's refusal of the open, a missing file among them.
    pub(crate) async fn open_existing(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref().to_path_buf();
        let seam = hylla_sqlite::Conn::open(move || {
            rusqlite::Connection::open_with_flags(path, existing_flags())
        })
        .await?;
        Ok(Self {
            seam,
            reader: None,
            queries: Arc::new(AtomicU64::new(0)),
            opening_permit: None,
            admission_root: None,
        })
    }

    /// Opens (creating if absent) the database file at `path`.
    ///
    /// # Errors
    /// The driver's refusal of the open.
    pub(crate) async fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref().to_path_buf();
        let seam = hylla_sqlite::Conn::open(move || rusqlite::Connection::open(path)).await?;
        Ok(Self {
            seam,
            reader: None,
            queries: Arc::new(AtomicU64::new(0)),
            opening_permit: None,
            admission_root: None,
        })
    }

    pub(crate) async fn open_admitted(
        path: &Path,
        root: RootAdmission,
        wait: Duration,
        retry: Duration,
        permit: &OperationPermit,
    ) -> Result<Self, Error> {
        let path = path.to_path_buf();
        let seam =
            hylla_sqlite::Conn::open_admitted(root.clone(), wait, retry, Some(permit), move || {
                rusqlite::Connection::open(path)
            })
            .await?;
        Ok(Self {
            seam,
            reader: None,
            queries: Arc::new(AtomicU64::new(0)),
            opening_permit: Some(permit.clone()),
            admission_root: Some(root),
        })
    }

    /// Opens the query-only reader beside the write connection. Called only
    /// once the file is migrated and in WAL: under the rollback journal a
    /// second connection's read would block on the writer's lock and gain
    /// nothing.
    ///
    /// `admitted` carries the root, its waits and the permit the open runs
    /// under; the reader then joins the same root, so a root copy drains its
    /// reads as it drains the writer's.
    ///
    /// # Errors
    /// The driver's refusal of the open or of `query_only`, or
    /// [`Error::Admission`] when the root refuses the permit.
    pub(crate) async fn attach_reader(
        &mut self,
        path: &Path,
        admitted: Option<(RootAdmission, Duration, Duration)>,
    ) -> Result<(), Error> {
        self.attach_reader_as(path, admitted, true).await
    }

    /// [`Connection::attach_reader`] for a file that must already be there: the reader's open
    /// never makes it.
    ///
    /// # Errors
    /// As [`Connection::attach_reader`], a missing file among them.
    pub(crate) async fn attach_existing_reader(&mut self, path: &Path) -> Result<(), Error> {
        self.attach_reader_as(path, None, false).await
    }

    async fn attach_reader_as(
        &mut self,
        path: &Path,
        admitted: Option<(RootAdmission, Duration, Duration)>,
        create: bool,
    ) -> Result<(), Error> {
        let path = path.to_path_buf();
        let open = move || {
            let conn = if create {
                rusqlite::Connection::open(path)?
            } else {
                rusqlite::Connection::open_with_flags(path, existing_flags())?
            };
            // Refused by SQLite itself, so no read routed here can write.
            conn.pragma_update(None, "query_only", true)?;
            Ok(conn)
        };
        let reader = match admitted {
            Some((root, wait, retry)) => {
                // The open is nested work of the operation already admitted,
                // never a fresh entry that a waiting root copy would refuse.
                let permit = self.opening_permit.as_ref().ok_or(Error::Admission(
                    hylla_sqlite::admission::AdmissionError::WrongRoot,
                ))?;
                hylla_sqlite::Conn::open_admitted(root, wait, retry, Some(permit), open).await?
            }
            None => hylla_sqlite::Conn::open(open).await?,
        };
        self.reader = Some(reader);
        Ok(())
    }

    /// Whether pure reads have a connection of their own.
    pub(crate) fn has_reader(&self) -> bool {
        self.reader.is_some()
    }

    /// The connection a pure read takes: the reader when there is one.
    fn read_seam(&self) -> &hylla_sqlite::Conn {
        self.reader.as_ref().unwrap_or(&self.seam)
    }

    pub(crate) fn scoped_admission(&self, permit: &OperationPermit) -> Result<Self, Error> {
        let root = self
            .admission_root
            .as_ref()
            .ok_or_else(|| Error::Admission(hylla_sqlite::admission::AdmissionError::WrongRoot))?;
        let accepted = root.nested(permit)?;
        let mut scoped = self.clone();
        scoped.opening_permit = Some(accepted);
        Ok(scoped)
    }

    pub(crate) fn finish_open(&mut self) {
        self.opening_permit = None;
    }

    async fn turn<T, E, F>(&self, operation: F) -> Result<T, E>
    where
        F: FnOnce(&mut rusqlite::Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: From<Error> + Send + 'static,
    {
        self.turn_on(&self.seam, operation).await
    }

    async fn turn_on<T, E, F>(&self, seam: &hylla_sqlite::Conn, operation: F) -> Result<T, E>
    where
        F: FnOnce(&mut rusqlite::Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: From<Error> + Send + 'static,
    {
        match &self.opening_permit {
            Some(permit) => seam.with_conn_admitted(permit, operation).await,
            None => seam.with_conn(operation).await,
        }
    }

    /// Opens a database that lives only as long as this handle and its clones.
    ///
    /// # Errors
    /// The driver's refusal of the open.
    pub(crate) async fn open_in_memory() -> Result<Self, Error> {
        let seam = hylla_sqlite::Conn::open(rusqlite::Connection::open_in_memory).await?;
        Ok(Self {
            seam,
            reader: None,
            queries: Arc::new(AtomicU64::new(0)),
            opening_permit: None,
            admission_root: None,
        })
    }

    /// Runs `operation` on the connection once every earlier caller is done.
    ///
    /// A transaction must begin and end inside `operation`.
    ///
    /// `E` is the caller's own error, so an operation can refuse with its
    /// domain's variants and still be one turn.
    ///
    /// # Errors
    /// Whatever `operation` returns, or [`SettingsError::Backend`] when the
    /// seam refuses: a transaction left open (rolled back, nothing stored), or
    /// a runtime that shut down before the turn came.
    pub(crate) async fn with_conn<T, E, F>(&self, operation: F) -> Result<T, E>
    where
        F: FnOnce(&rusqlite::Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: From<SettingsError> + Send + 'static,
    {
        self.turn(move |conn| operation(conn).map_err(Turn))
            .await
            .map_err(|Turn(error)| error)
    }

    /// [`Self::with_conn`] for an operation that only reads, on the reader
    /// when the handle has one. Its connection is query-only, so a write
    /// here is refused by SQLite rather than stored.
    ///
    /// # Errors
    /// As [`Self::with_conn`].
    pub(crate) async fn with_read<T, E, F>(&self, operation: F) -> Result<T, E>
    where
        F: FnOnce(&rusqlite::Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: From<SettingsError> + Send + 'static,
    {
        self.turn_on(self.read_seam(), move |conn| operation(conn).map_err(Turn))
            .await
            .map_err(|Turn(error)| error)
    }

    /// Runs one statement that returns no rows, on its own turn, and answers
    /// how many rows it changed.
    ///
    /// # Errors
    /// The driver's refusal of the statement.
    pub(crate) async fn execute(&self, sql: &str, params: impl IntoParams) -> Result<u64, Error> {
        let sql = sql.to_owned();
        let params = params.into_values();
        self.turn(move |conn| Ok(conn.run(&sql, params)?)).await
    }

    /// Runs one statement on its own turn and hands back every row it produced.
    ///
    /// # Errors
    /// The driver's refusal of the statement or of any step.
    pub(crate) async fn query(&self, sql: &str, params: impl IntoParams) -> Result<Rows, Error> {
        let sql = sql.to_owned();
        let params = params.into_values();
        let counter = Arc::clone(&self.queries);
        self.turn(move |conn| {
            let _previous = counter.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                Some(n.saturating_add(1))
            });
            Ok(Query::query(&*conn, &sql, params)?)
        })
        .await
    }

    /// [`Self::query`] for a statement that only reads, on the reader when the
    /// handle has one. Counted with [`Self::query`]'s dispatches.
    ///
    /// # Errors
    /// The driver's refusal of the statement or of any step; a write is
    /// refused there as `SQLITE_READONLY`.
    pub(crate) async fn read(&self, sql: &str, params: impl IntoParams) -> Result<Rows, Error> {
        let sql = sql.to_owned();
        let params = params.into_values();
        let counter = Arc::clone(&self.queries);
        self.turn_on(self.read_seam(), move |conn| {
            let _previous = counter.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                Some(n.saturating_add(1))
            });
            Ok(Query::query(&*conn, &sql, params)?)
        })
        .await
    }

    pub(crate) fn query_count(&self) -> u64 {
        self.queries.load(Ordering::Relaxed)
    }

    /// Sets how long SQLite itself waits on a rival's lock before refusing,
    /// on the write connection and then the reader, so both wait alike.
    ///
    /// # Errors
    /// The driver's refusal of the wait.
    pub(crate) async fn busy_timeout(&self, wait: Duration) -> Result<(), Error> {
        self.turn(move |conn| Ok::<_, Error>(conn.busy_timeout(wait)?))
            .await?;
        if let Some(reader) = &self.reader {
            self.turn_on(reader, move |conn| Ok::<_, Error>(conn.busy_timeout(wait)?))
                .await?;
        }
        Ok(())
    }
}

/// What this crate's tests arrange a store with. The `raw_` statements stand in
/// for a rival process holding a lock or a transaction open across awaits: they
/// run on the connection and take no turn, so nothing ends the transaction they
/// leave open.
#[cfg(test)]
impl Connection {
    /// Runs every statement in `sql` on one turn.
    ///
    /// # Errors
    /// The driver's refusal of any statement, or [`Error::TransactionLeftOpen`]
    /// when the batch begins a transaction it does not end.
    pub(crate) async fn execute_batch(&self, sql: &str) -> Result<(), Error> {
        let sql = sql.to_owned();
        self.turn(move |conn| Ok(conn.execute_batch(&sql)?)).await
    }

    /// Runs every statement in `sql`, leaving any transaction it opens open.
    pub(crate) async fn raw_execute_batch(&self, sql: &str) -> Result<(), Error> {
        Ok(self.seam.raw().await.execute_batch(sql)?)
    }

    /// Runs one statement that returns no rows.
    pub(crate) async fn raw_execute(
        &self,
        sql: &str,
        params: impl IntoParams,
    ) -> Result<u64, Error> {
        Ok(self.seam.raw().await.run(sql, params)?)
    }

    /// Runs one statement and hands back every row it produced.
    pub(crate) async fn raw_query(
        &self,
        sql: &str,
        params: impl IntoParams,
    ) -> Result<Rows, Error> {
        Ok(Query::query(&*self.seam.raw().await, sql, params)?)
    }
}
