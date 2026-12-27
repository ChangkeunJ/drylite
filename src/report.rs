use std::collections::BTreeSet;
use std::fmt;

use clap::ValueEnum;
use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Operation {
    Insert,
    Update,
    Delete,
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Insert => "INSERT",
            Self::Update => "UPDATE",
            Self::Delete => "DELETE",
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum Rule {
    Indirect,
    Insert,
    Update,
    Delete,
}

#[derive(Debug, Serialize)]
pub struct Cell {
    pub column: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Sample {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub key: Vec<(String, String)>,
    pub cells: Vec<Cell>,
    pub omitted: usize,
}

#[derive(Debug, Serialize)]
pub struct Group {
    pub statement: usize,
    pub depth: u32,
    pub table: String,
    pub operation: Operation,
    pub writes: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<Sample>,
}

#[derive(Debug, Serialize, Default)]
pub struct Summary {
    pub writes: u64,
    pub direct: u64,
    pub indirect: u64,
    pub tables: usize,
    pub inserts: u64,
    pub updates: u64,
    pub deletes: u64,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub version: u8,
    pub sqlite: &'static str,
    pub demo: bool,
    pub foreign_keys: bool,
    pub recursive_triggers: bool,
    pub statements: usize,
    pub sample_limit: usize,
    pub summary: Summary,
    pub groups: Vec<Group>,
    pub violations: Vec<String>,
}

impl Report {
    pub fn new(groups: Vec<Group>, statements: usize, opts: &crate::Options) -> Self {
        let mut summary = Summary::default();
        let mut tables = BTreeSet::new();
        for group in &groups {
            let count = group.writes;
            tables.insert(&group.table);
            summary.writes += count;
            if group.depth == 0 {
                summary.direct += count;
            } else {
                summary.indirect += count;
            }
            match group.operation {
                Operation::Insert => summary.inserts += count,
                Operation::Update => summary.updates += count,
                Operation::Delete => summary.deletes += count,
            }
        }
        summary.tables = tables.len();

        let mut violations = Vec::new();
        if let Some(max) = opts.max_writes
            && summary.writes > max
        {
            violations.push(format!(
                "{} writes exceed the limit of {max}",
                summary.writes
            ));
        }
        for (rule, count, label) in [
            (Rule::Indirect, summary.indirect, "indirect writes"),
            (Rule::Insert, summary.inserts, "inserts"),
            (Rule::Update, summary.updates, "updates"),
            (Rule::Delete, summary.deletes, "deletes"),
        ] {
            if count > 0 && opts.fail_on.contains(&rule) {
                violations.push(format!("Blocked {label} ({count})"));
            }
        }
        for name in tables {
            if opts.deny_table.iter().any(|t| t.eq_ignore_ascii_case(name)) {
                violations.push(format!("Write to protected table {name}"));
            }
        }
        Self {
            version: 1,
            sqlite: rusqlite::version(),
            demo: opts.demo,
            foreign_keys: opts.foreign_keys,
            recursive_triggers: opts.recursive_triggers,
            statements,
            sample_limit: opts.sample,
            summary,
            groups,
            violations,
        }
    }
}
