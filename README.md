# drylite

**See what a SQLite write will do before you run it.** A Rust CLI that runs your SQL on a private, in-memory copy and shows every row write it observes, including trigger and foreign key actions.

[Download v0.1.0](https://github.com/ChangkeunJ/drylite/releases/tag/v0.1.0) · [Interactive demo (download HTML)](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-demo.html) · [한국어](README.ko.md) · [MIT](LICENSE)

```sh
drylite --demo
```

**One DELETE. 36 row writes.** Removing one workspace deletes 3 projects, 24 deployments and 5 memberships. Two invoices lose their workspace ID. A trigger records the removal.

[![drylite showing one direct and 35 indirect writes across six tables, with invoice 901 changing from workspace 7 to NULL](docs/preview.png)](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-demo.html)

SQLite’s [`changes()`](https://sqlite.org/c3ref/changes.html) returns **1** for this statement. drylite uses SQLite’s [pre-update hook](https://sqlite.org/c3ref/preupdate_blobwrite.html) to show you where the other 35 writes went.

## Install

Download the archive for your machine. Extract it and run `./drylite --demo` from the extracted folder, or `.\drylite.exe --demo` in PowerShell. SQLite is bundled.

| Platform | x86-64 | ARM64 |
| --- | --- | --- |
| Linux | [Static binary](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-v0.1.0-linux-x86_64.tar.gz) | [Static binary](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-v0.1.0-linux-aarch64.tar.gz) |
| macOS 13+ | [Intel](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-v0.1.0-macos-x86_64.tar.gz) | [Apple silicon](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-v0.1.0-macos-aarch64.tar.gz) |
| Windows 10+ | [ZIP](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-v0.1.0-windows-x86_64.zip) | — |

[SHA-256 checksums](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/SHA256SUMS) · The macOS and Windows builds have no publisher certificate. The macOS builds are cross-compiled and have not been tested on a Mac.

To build from source, install Rust 1.89+, a C compiler, Clang and libclang development files for bindgen. On Ubuntu, the native build dependencies are `build-essential clang libclang-dev`.

```sh
cargo install --locked --git https://github.com/ChangkeunJ/drylite --tag v0.1.0
```

## Preview a change

```sh
# No database needed. Open preview.html in your browser, even offline.
drylite --demo --sample 3 --format html > preview.html

# With your own SQLite file
drylite app.db 'DELETE FROM workspaces WHERE id = 7'
drylite app.db --file cleanup.sql --format json > preview.json
echo 'UPDATE invoices SET cents = 0 WHERE id = 901' | drylite app.db --sample 1
```

Always redirect output to a **new file**. Your shell truncates the destination before drylite starts.

To reproduce the demo from a checkout, run `sqlite3 demo.db < examples/workspaces.sql` in a fresh directory containing the examples, then `drylite demo.db -f examples/remove.sql`. Try adding `--no-foreign-keys` to see which writes remain.

## Put a limit on a cleanup script

```sh
drylite app.db -f cleanup.sql --max-writes 100 --deny-table invoices --fail-on indirect
```

The preview runs to completion so you can see every violation. You can also write a Markdown table to a GitHub Actions job summary if drylite is on your runner’s PATH.

```sh
drylite app.db -f cleanup.sql --format markdown --max-writes 100 >> "$GITHUB_STEP_SUMMARY"
```

| Rule | Exits with 1 when |
| --- | --- |
| `--max-writes N` | Total writes exceed N, including indirect writes |
| `--deny-table NAME` | A write touches this table at any depth. Repeat for multiple names. ASCII case is ignored. |
| `--fail-on indirect,delete` | Any listed kind occurs. Choose from `indirect`, `insert`, `update`, `delete`. |

Exit **0** means the preview passed. Exit **1** includes the full report. Exit **2** indicates an input or execution error and produces no partial preview.

## Read a report

- **Direct** writes run at depth 0. A trigger or foreign key action increases the depth. A depth of 2 means two nested actions. SQLite does not identify the parent action by name.
- A **write** is one observed row operation. Updating a row twice counts twice. A same-value update can count, and `REPLACE` can produce a delete and an insert. Rolled-back scripts return an error.
- **JSON** has `version: 1`, SQLite version and settings, `summary`, `groups` and `violations`. Each group has a 1-based statement number, depth, table, operation and write count. A statement with zero writes has no groups.
- **Values are omitted by default.** `--sample N` includes the first N writes in each group (up to 10). Updates show the original declared primary key when available and changed stored columns. Samples show up to 16 cells, shorten text after 80 characters and summarize blobs by length. JSON sample values are display strings. SQL `NULL` appears as `"NULL"` and a missing side as JSON `null`.

## How it works and where it stops

1. Open a trusted, existing SQLite file read-only. Pin a read transaction and use [SQLite backup](https://sqlite.org/backup.html) to copy the committed snapshot, including committed WAL pages. Close the source before preparing the supplied SQL. SQLite may take read locks and use WAL sidecar files.
2. Run the script in order in one in-memory transaction. Drain `RETURNING` results and check deferred constraints at commit. The copy is then discarded. There is no apply command.
3. Group observed writes by statement, depth, table and operation. Reports omit the input SQL and database path, apart from the built-in demo query. Review schema names, samples and diagnostics before sharing.

Supports `INSERT`, `UPDATE`, `DELETE`, `REPLACE`, CTEs, UPSERT and `RETURNING`. Use concrete values. Schema changes, transaction commands, PRAGMAs, attachments and writes to virtual or shadow tables are rejected. Custom functions, extensions and application-specific collations are unavailable.

Foreign keys default to **on** and recursive triggers to **off**. Match your application with `--no-foreign-keys` or `--recursive-triggers`. Concurrent changes, SQLite versions, connection state, time and randomness can change a later result.

The default snapshot and database image limit is 256 MiB (`--max-mib`). SQL input is limited to 4 MiB of UTF-8. The default SQL time budget is 10 seconds (`--timeout-ms`), checked periodically. These limits do not cap total memory or provide a sandbox. Use trusted inputs.

## Development

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo run --locked -- --demo
```

For unexpected counts, please include a minimal schema, synthetic rows, the SQL and the expected result in an [issue](https://github.com/ChangkeunJ/drylite/issues). Keep private databases and row values out of bug reports.

[MIT License](LICENSE) © 2026 ChangkeunJ
