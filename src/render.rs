use std::fmt::Write;

use unicode_width::UnicodeWidthStr;

use crate::DEMO_SQL;
use crate::report::{Group, Operation, Report, Sample};

/// Keep each field on one line, including identifiers supplied by the database.
pub fn safe(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

fn label(g: &Group) -> String {
    if g.depth == 0 {
        "direct".into()
    } else {
        format!("depth {}", g.depth)
    }
}

fn describe(s: &Sample) -> String {
    let mut cells: Vec<_> = s
        .cells
        .iter()
        .map(|c| match (&c.before, &c.after) {
            (Some(old), Some(new)) => format!("{} {old} → {new}", c.column),
            (Some(v), None) | (None, Some(v)) => format!("{}={v}", c.column),
            _ => unreachable!(),
        })
        .collect();
    if s.omitted > 0 {
        cells.push(format!("+{} columns", s.omitted));
    }
    if cells.is_empty() {
        cells.push("No declared stored column values changed".to_owned());
    }
    let mut fields: Vec<_> = s.key.iter().map(|(k, v)| format!("{k}={v}")).collect();
    fields.extend(cells);
    safe(&fields.join("  ·  "))
}

fn paint(text: &str, style: &str, color: bool) -> String {
    if color {
        format!("\x1b[{style}m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}

fn count(n: u64, noun: &str) -> String {
    let suffix = if n == 1 { "" } else { "s" };
    format!("{n} {noun}{suffix}")
}

fn switches(r: &Report) -> String {
    let toggle = |on| if on { "on" } else { "off" };
    format!(
        "foreign keys {}  ·  recursive triggers {}",
        toggle(r.foreign_keys),
        toggle(r.recursive_triggers)
    )
}

pub fn terminal(r: &Report, color: bool) -> String {
    let s = &r.summary;
    let mut out = String::new();
    let heading = paint("drylite", "1;36", color);
    writeln!(
        out,
        "{heading}  /  SQLite {}  ·  in-memory preview",
        r.sqlite
    )
    .unwrap();
    if r.demo {
        writeln!(out, "{}", paint(DEMO_SQL.trim(), "2", color)).unwrap();
    }
    let total = paint(&count(s.writes, "write"), "1", color);
    let indirect = paint(
        &format!("{} indirect", s.indirect),
        "1;33",
        color && s.indirect > 0,
    );
    writeln!(
        out,
        "\n{total}    {} direct    {indirect}    {}",
        s.direct,
        count(s.tables as u64, "table")
    )
    .unwrap();
    let width = r
        .groups
        .iter()
        .map(|g| safe(&g.table).width())
        .max()
        .unwrap_or(0)
        .clamp(12, 44);
    let mut current = 0;
    for g in &r.groups {
        if current != g.statement {
            current = g.statement;
            if r.statements > 1 {
                writeln!(out, "\nStatement {current}").unwrap();
            } else {
                out.push('\n');
            }
        }
        let name = safe(&g.table);
        let padding = " ".repeat(width.saturating_sub(name.width()));
        let style = match g.operation {
            Operation::Insert => "32",
            Operation::Delete => "31",
            Operation::Update => "33",
        };
        let op = paint(&g.operation.to_string(), style, color);
        writeln!(
            out,
            "  {:<11} {op}   {name}{padding}  {:>6}",
            label(g),
            g.writes
        )
        .unwrap();
        for sample in &g.samples {
            writeln!(out, "    {}", paint(&describe(sample), "2", color)).unwrap();
        }
    }
    if s.writes == 0 {
        writeln!(out, "\nNo row writes recorded.").unwrap();
    }
    writeln!(
        out,
        "\n{}  ·  {}",
        switches(r),
        count(r.statements as u64, "statement")
    )
    .unwrap();
    for message in &r.violations {
        writeln!(out, "{}  {}", paint("FAIL", "1;31", color), safe(message)).unwrap();
    }
    out
}

fn code(s: &str) -> String {
    let mut out = String::from("<code>");
    for c in safe(s).chars() {
        if c.is_ascii_punctuation() && !matches!(c, '-' | '_' | '.') {
            write!(out, "&#{};", u32::from(c)).unwrap();
        } else {
            out.push(c);
        }
    }
    out.push_str("</code>");
    out
}

pub fn markdown(r: &Report) -> String {
    let s = &r.summary;
    let mut out = format!(
        "### drylite · SQLite write preview\n\n**{}** · {} direct · {} indirect · {}\n\n",
        count(s.writes, "write"),
        s.direct,
        s.indirect,
        count(s.tables as u64, "table")
    );
    for message in &r.violations {
        writeln!(out, "> **FAIL** {}\n", code(message)).unwrap();
    }
    if !r.groups.is_empty() {
        out.push_str("| Statement | Origin | Operation | Table | Writes |\n| ---: | --- | --- | --- | ---: |\n");
        for g in &r.groups {
            writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                g.statement,
                label(g),
                g.operation,
                code(&g.table),
                g.writes
            )
            .unwrap();
        }
    }
    if r.sample_limit > 0 {
        for g in &r.groups {
            for sample in &g.samples {
                writeln!(
                    out,
                    "\n- Statement {} {} {} · {}",
                    g.statement,
                    g.operation,
                    code(&g.table),
                    code(&describe(sample))
                )
                .unwrap();
            }
        }
    }
    writeln!(
        out,
        "\nSQLite {} · {} · {}",
        r.sqlite,
        switches(r),
        count(r.statements as u64, "statement")
    )
    .unwrap();
    out
}

pub fn html(report: &Report) -> anyhow::Result<String> {
    // The JSON is data, never an HTML fragment. Escape every possible script end tag.
    let json = serde_json::to_string(report)?.replace('<', "\\u003c");
    Ok(include_str!("report.html").replacen("__DRYLITE_DATA__", &json, 1))
}
