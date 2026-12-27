use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use rusqlite::backup::{Backup, StepResult};
use rusqlite::config::DbConfig::*;
use rusqlite::fallible_iterator::FallibleIterator;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::limits::Limit;
use rusqlite::{Batch, Connection, Error, ErrorCode, OpenFlags};

use crate::{Options, report::Report, trace::Trace};

const MIB: i64 = 1024 * 1024;

fn snapshot(path: &Path, dest: &mut Connection, max_mib: u32) -> Result<()> {
    let path = path.canonicalize().context("cannot find database")?;
    ensure!(path.is_file(), "database must be a regular file");
    let source = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .context("cannot open database read-only")?;
    source.busy_timeout(Duration::from_secs(2))?;
    source.set_db_config(SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;

    // Pin one read snapshot for both the size check and the backup, including
    // committed pages still in the WAL. Release it before preparing user SQL.
    source.execute_batch("BEGIN")?;
    let pages: i64 = source.pragma_query_value(None, "page_count", |row| row.get(0))?;
    let size: i64 = source.pragma_query_value(None, "page_size", |row| row.get(0))?;
    ensure!(pages > 0, "database is empty");
    ensure!(
        pages * size <= i64::from(max_mib) * MIB,
        "snapshot exceeds {max_mib} MiB, increase --max-mib if you have enough RAM"
    );
    dest.pragma_update(None, "page_size", size)?;
    let backup = Backup::new(&source, dest)?;
    match backup.step(-1)? {
        StepResult::Done => Ok(()),
        StepResult::Busy | StepResult::Locked => {
            bail!("database is busy, retry after the writer finishes")
        }
        _ => bail!("incomplete SQLite snapshot"),
    }
}

fn restrict(db: &mut Connection) -> Result<()> {
    let blocked: HashSet<String> = db
        .prepare("SELECT name FROM pragma_table_list WHERE type IN ('virtual', 'shadow')")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    db.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    db.set_db_config(SQLITE_DBCONFIG_ENABLE_ATTACH_CREATE, false)?;
    db.set_db_config(SQLITE_DBCONFIG_ENABLE_ATTACH_WRITE, false)?;
    db.authorizer(Some(move |ctx: AuthContext<'_>| {
        use AuthAction::*;
        match ctx.action {
            Insert { table_name } | Update { table_name, .. } | Delete { table_name } => {
                if ctx.database_name != Some("main")
                    || table_name.starts_with("sqlite_")
                    || blocked.contains(table_name)
                {
                    Authorization::Deny
                } else if matches!(ctx.action, Delete { .. }) {
                    // SQLITE_IGNORE for DELETE forces row-by-row deletion instead of truncation.
                    Authorization::Ignore
                } else {
                    Authorization::Allow
                }
            }
            Function { function_name } if !function_name.eq_ignore_ascii_case("load_extension") => {
                Authorization::Allow
            }
            Read { .. } | Select | Recursive => Authorization::Allow,
            _ => Authorization::Deny,
        }
    }))?;
    Ok(())
}

fn explain(error: Error) -> anyhow::Error {
    match error {
        // RAISE() in a trigger can build its message from actual row values.
        Error::SqliteFailure(e, _)
            if e.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER =>
        {
            anyhow!("a trigger rejected the write (trigger message hidden)")
        }
        Error::SqliteFailure(e, _) if e.code == ErrorCode::OperationInterrupted => {
            anyhow!("execution timed out, adjust --timeout-ms")
        }
        Error::SqliteFailure(e, _) if e.code == ErrorCode::AuthorizationForStatementDenied => {
            anyhow!(
                "only data changes are supported. Remove DDL, transaction commands, PRAGMAs, attachments and virtual table writes"
            )
        }
        Error::SqliteFailure(e, _) if e.code == ErrorCode::DiskFull => {
            anyhow!("preview grew past --max-mib")
        }
        // rusqlite's normal display for SqlInputError includes the full script.
        Error::SqlInputError { msg, offset, .. } => anyhow!("{msg} (byte {offset})"),
        other => other.into(),
    }
}

fn execution_error(error: Error) -> anyhow::Error {
    // Functions such as json_extract() interpolate arguments into runtime errors.
    // Keep prepare-time diagnostics (missing table, syntax errors) separate.
    match error {
        Error::SqliteFailure(e, _) if e.code == ErrorCode::Unknown => {
            anyhow!("SQLite execution failed (runtime message hidden to protect row values)")
        }
        other => explain(other),
    }
}

pub fn preview(opts: &Options, sql: &str) -> Result<Report> {
    let mut db = Connection::open_in_memory()?;
    db.set_db_config(SQLITE_DBCONFIG_DEFENSIVE, true)?;
    db.set_db_config(SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    db.pragma_update(None, "temp_store", "MEMORY")?;
    if opts.demo {
        db.execute_batch(include_str!("../examples/workspaces.sql"))?;
    } else {
        snapshot(
            opts.database
                .as_deref()
                .context("provide a database or --demo")?,
            &mut db,
            opts.max_mib,
        )
        .context("cannot snapshot database")?;
    }
    db.set_db_config(SQLITE_DBCONFIG_ENABLE_FKEY, opts.foreign_keys)?;
    db.pragma_update(None, "recursive_triggers", opts.recursive_triggers)?;
    let size: i64 = db.pragma_query_value(None, "page_size", |row| row.get(0))?;
    let max_pages = (i64::from(opts.max_mib) * MIB / size).min(4_294_967_294);
    db.pragma_update(None, "max_page_count", max_pages)?;
    let trace = Trace::install(&mut db, opts.sample)?;
    db.execute_batch("BEGIN")?;
    restrict(&mut db)?;

    let start = Instant::now();
    let budget = Duration::from_millis(u64::from(opts.timeout_ms));
    db.progress_handler(1_000, Some(move || start.elapsed() >= budget))?;
    let mut count = 0;
    let mut batch = Batch::new(&db, sql);
    while let Some(mut stmt) = batch
        .next()
        .map_err(explain)
        .with_context(|| format!("statement {}", count + 1))?
    {
        count += 1;
        ensure!(
            start.elapsed() < budget,
            "execution timed out, adjust --timeout-ms"
        );
        ensure!(
            !stmt.readonly() && stmt.is_explain() == 0,
            "statement {count} is not a write. Use INSERT, UPDATE, REPLACE or DELETE"
        );
        ensure!(
            stmt.parameter_count() == 0,
            "statement {count} contains unbound parameters"
        );
        trace.start(count)?;
        // Step to completion even when the statement has a RETURNING clause.
        let mut rows = stmt.raw_query();
        while rows
            .next()
            .map_err(execution_error)
            .with_context(|| format!("statement {count}"))?
            .is_some()
        {}
    }
    db.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)?;
    // COMMIT on the private copy checks deferred constraints. No partial reports.
    db.execute_batch("COMMIT")
        .map_err(execution_error)
        .context("in-memory commit failed")?;
    Ok(Report::new(trace.finish()?, count, opts))
}
