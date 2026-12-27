mod engine;
mod render;
mod report;
mod trace;

use std::fs::File;
use std::io::{self, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail, ensure};
use clap::{ArgAction, Parser, ValueEnum};

use report::Rule;

const DEMO_SQL: &str = include_str!("../examples/remove.sql");
const SQL_LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
    Markdown,
    Html,
}

#[derive(Debug, Parser)]
#[command(
    name = "drylite",
    version,
    about = "Preview SQLite writes, including triggers and foreign key cascades",
    after_help = "Examples:\n  drylite --demo\n  drylite app.db 'DELETE FROM workspaces WHERE id = 7'\n  drylite app.db -f cleanup.sql --format html > report.html\n  drylite app.db -f cleanup.sql --max-writes 50 --fail-on indirect\n\nExit codes: 0 success, 1 policy violation, 2 input or execution error."
)]
struct Options {
    /// Existing SQLite database to open read-only
    #[arg(required_unless_present = "demo")]
    database: Option<PathBuf>,

    /// SQL to preview. Reads standard input if omitted
    #[arg(conflicts_with = "file")]
    sql: Option<String>,

    /// Try a workspace deletion on the built-in example
    #[arg(long, conflicts_with_all = ["database", "sql", "file"])]
    demo: bool,

    /// Read a UTF-8 SQL script
    #[arg(short, long, value_name = "PATH")]
    file: Option<PathBuf>,

    /// Output on stdout
    #[arg(long, value_enum, default_value = "text")]
    format: Format,

    /// Include values from up to N writes per group (0–10). May reveal sensitive data
    #[arg(long, value_name = "N", default_value_t = 0, value_parser = sample_limit)]
    sample: usize,

    /// Exit 1 when the total number of row writes exceeds N
    #[arg(long, value_name = "N")]
    max_writes: Option<u64>,

    /// Exit 1 on any matching write (comma-separated or repeated)
    #[arg(long, value_enum, value_delimiter = ',')]
    fail_on: Vec<Rule>,

    /// Exit 1 if this table is written, even indirectly (repeatable)
    #[arg(long, value_name = "NAME")]
    deny_table: Vec<String>,

    /// Disable foreign key enforcement in the preview
    #[arg(long = "no-foreign-keys", action = ArgAction::SetFalse)]
    foreign_keys: bool,

    /// Enable SQLite recursive triggers
    #[arg(long)]
    recursive_triggers: bool,

    /// Maximum snapshot and database image size in MiB
    #[arg(long, default_value_t = 256, value_parser = clap::value_parser!(u32).range(1..))]
    max_mib: u32,

    /// Time budget for executing SQL, in milliseconds
    #[arg(long, default_value_t = 10_000, value_parser = clap::value_parser!(u32).range(1..))]
    timeout_ms: u32,
}

fn sample_limit(s: &str) -> Result<usize, &'static str> {
    s.parse()
        .ok()
        .filter(|n| *n <= 10)
        .ok_or("expected 0 to 10")
}

impl Options {
    fn input(&self) -> Result<String> {
        if self.demo {
            return Ok(DEMO_SQL.to_owned());
        }
        let sql = if let Some(s) = &self.sql {
            s.to_owned()
        } else {
            let reader: Box<dyn Read> = if let Some(path) = &self.file {
                Box::new(File::open(path).context("cannot open SQL file")?)
            } else if io::stdin().is_terminal() {
                bail!("pass SQL, use --file, or pipe SQL on standard input");
            } else {
                Box::new(io::stdin())
            };
            let mut s = String::new();
            reader
                .take(SQL_LIMIT + 1)
                .read_to_string(&mut s)
                .context("cannot read UTF-8 SQL")?;
            s
        };
        ensure!(sql.len() as u64 <= SQL_LIMIT, "SQL exceeds 4 MiB");
        ensure!(!sql.contains('\0'), "SQL contains a NUL byte");
        Ok(sql)
    }
}

fn run(opts: Options) -> Result<ExitCode> {
    let sql = opts.input()?;
    let report = engine::preview(&opts, &sql)?;
    let output = match opts.format {
        Format::Text => render::terminal(
            &report,
            io::stdout().is_terminal()
                && std::env::var_os("NO_COLOR").is_none()
                && std::env::var("TERM").as_deref() != Ok("dumb"),
        ),
        Format::Json => serde_json::to_string_pretty(&report)?,
        Format::Markdown => render::markdown(&report),
        Format::Html => render::html(&report)?,
    };
    if let Err(err) = writeln!(io::stdout().lock(), "{}", output.trim_end())
        && err.kind() != io::ErrorKind::BrokenPipe
    {
        return Err(err.into());
    }
    Ok(ExitCode::from(u8::from(!report.violations.is_empty())))
}

fn main() -> ExitCode {
    match run(Options::parse()) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("drylite: {}", render::safe(&format!("{err:#}")));
            ExitCode::from(2)
        }
    }
}
