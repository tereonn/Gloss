//! How a statement is run: the errors of the database become those of the system, and a write of
//! several statements is done whole or not at all.

use std::io;

use rusqlite::types::FromSql;
use rusqlite::{Connection, Params, Row, TransactionBehavior};

/// Returns column `index` of `row`.
///
/// # Errors
///
/// Returns the error of the database, also for a value of another type.
pub fn column<T: FromSql>(row: &Row, index: usize) -> io::Result<T> {
    row.get(index).map_err(io::Error::other)
}

/// Returns the rows `select` finds with `values`, in its order, each as `read` returns it.
///
/// # Errors
///
/// Returns the error of the database, or the first of `read`.
pub fn rows<T>(
    connection: &Connection,
    select: &str,
    values: impl Params,
    mut read: impl FnMut(&Row) -> io::Result<T>,
) -> io::Result<Vec<T>> {
    let mut select = connection
        .prepare_cached(select)
        .map_err(io::Error::other)?;
    let mut rows = select.query(values).map_err(io::Error::other)?;

    let mut found = Vec::new();
    while let Some(row) = rows.next().map_err(io::Error::other)? {
        found.push(read(row)?);
    }

    Ok(found)
}

/// Returns the only row `select` finds with `values`, as `read` returns it; `None` when it finds
/// none.
///
/// # Errors
///
/// Returns the error of the database, or that of `read`.
pub fn row<T>(
    connection: &Connection,
    select: &str,
    values: impl Params,
    read: impl FnMut(&Row) -> io::Result<T>,
) -> io::Result<Option<T>> {
    Ok(rows(connection, select, values, read)?.pop())
}

/// Returns the row of `select` with `values`, a query that always has one: a count, or whether
/// something exists.
///
/// # Errors
///
/// Returns the error of the database, or that of `read`.
pub fn always<T>(
    connection: &Connection,
    select: &str,
    values: impl Params,
    read: impl FnMut(&Row) -> io::Result<T>,
) -> io::Result<T> {
    row(connection, select, values, read)?
        .ok_or_else(|| io::Error::other("a query of the database that always has a row has none"))
}

/// Runs `statement`, which writes, with `values`.
///
/// # Errors
///
/// Returns the error of the database.
pub fn execute(connection: &Connection, statement: &str, values: impl Params) -> io::Result<()> {
    connection
        .prepare_cached(statement)
        .and_then(|mut statement| statement.execute(values))
        .map(drop)
        .map_err(io::Error::other)
}

/// Does `write` in the database of `connection`: either all of it is done or, when it fails,
/// nothing is.
///
/// The lock of the database is taken before `write` starts: what it reads is still true when it
/// writes.
///
/// # Errors
///
/// Returns the error of the database, or that of `write`.
pub fn transaction<T>(
    connection: &mut Connection,
    write: impl FnOnce(&Connection) -> io::Result<T>,
) -> io::Result<T> {
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(io::Error::other)?;
    let written = write(&transaction)?;
    transaction.commit().map_err(io::Error::other)?;

    Ok(written)
}
