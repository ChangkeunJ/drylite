use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail, ensure};
use rusqlite::Connection;
use rusqlite::hooks::{Action, PreUpdateCase};
use rusqlite::types::ValueRef;

use crate::report::{Cell, Group, Operation, Sample};

const MAX_CELLS: usize = 16;
const MAX_CHARS: usize = 80;

struct Column {
    index: i32,
    name: String,
    primary: bool,
}

type Schema = HashMap<String, Vec<Column>>;

fn columns(db: &Connection) -> Result<Schema> {
    let mut stmt = db.prepare(
        "SELECT t.name, c.cid, c.name, c.pk
         FROM pragma_table_list t JOIN pragma_table_xinfo(t.name, t.schema) c
         WHERE t.schema = 'main' AND t.type = 'table' AND c.hidden != 2
         ORDER BY t.name, c.cid",
    )?;
    let mut schema = Schema::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        schema.entry(row.get(0)?).or_default().push(Column {
            index: row.get(1)?,
            name: row.get(2)?,
            primary: row.get::<_, i32>(3)? > 0,
        });
    }
    Ok(schema)
}

fn display(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Null => "NULL".into(),
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(n) => format!("{n:?}"),
        ValueRef::Blob(bytes) => format!("<blob {} bytes>", bytes.len()),
        ValueRef::Text(bytes) => match std::str::from_utf8(bytes) {
            Ok(s) => {
                let mut chars = s.chars();
                let short: String = chars.by_ref().take(MAX_CHARS).collect();
                let more = if chars.next().is_some() { "…" } else { "" };
                format!("'{}{more}'", short.replace('\'', "''"))
            }
            Err(_) => format!("<invalid UTF-8, {} bytes>", bytes.len()),
        },
    }
}

fn sample(case: &PreUpdateCase, columns: &[Column]) -> Result<Sample> {
    let mut key = Vec::new();
    let mut cells = Vec::new();
    let mut omitted = 0;
    for col in columns {
        let i = col.index;
        let (before, after) = match case {
            PreUpdateCase::Insert(new) => (None, Some(new.get_new_column_value(i)?)),
            PreUpdateCase::Delete(old) => (Some(old.get_old_column_value(i)?), None),
            PreUpdateCase::Update {
                old_value_accessor: old,
                new_value_accessor: new,
            } => (
                Some(old.get_old_column_value(i)?),
                Some(new.get_new_column_value(i)?),
            ),
            PreUpdateCase::Unknown => bail!("unknown SQLite write"),
        };
        if col.primary
            && let Some(value) = before
            && after.is_some()
            && key.len() < MAX_CELLS
        {
            key.push((col.name.clone(), display(value)));
        }
        if before == after {
            continue;
        }
        if cells.len() == MAX_CELLS {
            omitted += 1;
            continue;
        }
        cells.push(Cell {
            column: col.name.clone(),
            before: before.map(display),
            after: after.map(display),
        });
    }
    Ok(Sample {
        key,
        cells,
        omitted,
    })
}

#[derive(Default)]
struct Recorder {
    statement: usize,
    groups: BTreeMap<(usize, u32, String, Operation), Group>,
    error: Option<anyhow::Error>,
}

impl Recorder {
    fn record(
        &mut self,
        table: &str,
        case: &PreUpdateCase,
        schema: &Schema,
        limit: usize,
    ) -> Result<()> {
        let (operation, depth) = match case {
            PreUpdateCase::Insert(new) => (Operation::Insert, new.get_query_depth()),
            PreUpdateCase::Delete(old) => (Operation::Delete, old.get_query_depth()),
            PreUpdateCase::Update {
                old_value_accessor, ..
            } => (Operation::Update, old_value_accessor.get_query_depth()),
            PreUpdateCase::Unknown => bail!("unknown SQLite write"),
        };
        let depth = u32::try_from(depth)?;
        let statement = self.statement;
        let key = (statement, depth, table.to_owned(), operation);
        let group = self.groups.entry(key).or_insert_with(|| Group {
            statement,
            depth,
            table: table.to_owned(),
            operation,
            writes: 0,
            samples: Vec::new(),
        });
        group.writes += 1;
        if group.samples.len() < limit {
            let cols = schema.get(table).context("missing column metadata")?;
            group
                .samples
                .push(sample(case, cols).context("cannot capture values, try without --sample")?);
        }
        Ok(())
    }
}

/// SQLite owns the callback for the connection's lifetime. Values are copied
/// inside that callback only when a sample is requested.
pub struct Trace(Arc<Mutex<Recorder>>);

impl Trace {
    pub fn install(db: &mut Connection, limit: usize) -> Result<Self> {
        let schema = if limit == 0 {
            Schema::new()
        } else {
            columns(db)?
        };
        let shared = Arc::new(Mutex::new(Recorder::default()));
        let sink = Arc::clone(&shared);
        db.preupdate_hook(Some(
            move |_: Action, _: &str, table: &str, case: &PreUpdateCase| {
                if let Ok(mut state) = sink.lock()
                    && state.error.is_none()
                    && let Err(e) = state.record(table, case, &schema, limit)
                {
                    state.error = Some(e);
                }
            },
        ))?;
        Ok(Self(shared))
    }

    pub fn start(&self, statement: usize) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("write trace interrupted"))?
            .statement = statement;
        Ok(())
    }

    pub fn finish(self) -> Result<Vec<Group>> {
        let mut state = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("write trace interrupted"))?;
        if let Some(e) = state.error.take() {
            return Err(e);
        }
        ensure!(
            state.statement > 0,
            "expected at least one SQL write statement"
        );
        Ok(std::mem::take(&mut state.groups).into_values().collect())
    }
}
