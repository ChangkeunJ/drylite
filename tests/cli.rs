use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const EXAMPLE: &str = include_str!("../examples/workspaces.sql");
const DELETE: &str = include_str!("../examples/remove.sql");

fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_drylite"))
}

fn fixture(sql: &str) -> TempDir {
    let dir = tempdir().unwrap();
    let db = Connection::open(dir.path().join("test.sqlite")).unwrap();
    db.execute_batch(sql).unwrap();
    dir
}

fn file(dir: &TempDir) -> std::path::PathBuf {
    dir.path().join("test.sqlite")
}

fn run(path: &Path, args: &[&str]) -> Output {
    binary().arg(path).args(args).output().unwrap()
}

fn read_json(out: Output, expected: i32) -> Value {
    assert_eq!(out.status.code(), Some(expected), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn reject(out: Output) -> String {
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn one_delete_has_35_indirect_writes_and_does_not_touch_the_source() {
    let dir = fixture(EXAMPLE);
    let path = file(&dir);
    let original = fs::read(&path).unwrap();
    let report = read_json(run(&path, &[DELETE, "--format", "json"]), 0);
    assert_eq!(
        report["summary"],
        json!({
            "writes":36, "direct":1, "indirect":35, "tables":6,
            "inserts":1, "updates":2, "deletes":33
        })
    );
    assert_eq!(report["groups"][5]["table"], "deployments");
    assert_eq!(report["groups"][5]["depth"], 2);
    assert_eq!(report["groups"][5]["writes"], 24);
    assert!(!report.to_string().contains("Orchard"));
    assert!(!report.to_string().contains("samples"));
    let demo = read_json(
        binary()
            .args(["--demo", "--format", "json"])
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(report["groups"], demo["groups"]);
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn policy_thresholds_are_inclusive_and_count_indirect_writes() {
    let dir = fixture(EXAMPLE);
    let path = file(&dir);
    let ok = read_json(
        run(&path, &[DELETE, "--max-writes", "36", "--format", "json"]),
        0,
    );
    assert_eq!(ok["violations"], json!([]));
    let fail = read_json(
        run(
            &path,
            &[
                DELETE,
                "--max-writes",
                "35",
                "--fail-on",
                "indirect,insert",
                "--fail-on",
                "update",
                "--deny-table",
                "DEPLOYMENTS",
                "--deny-table",
                "unused",
                "--format",
                "json",
            ],
        ),
        1,
    );
    assert_eq!(
        fail["violations"],
        json!([
            "36 writes exceed the limit of 35",
            "Blocked indirect writes (35)",
            "Blocked inserts (1)",
            "Blocked updates (2)",
            "Write to protected table deployments"
        ])
    );
    assert_eq!(ok["summary"], fail["summary"]);
    let empty = read_json(
        run(
            &path,
            &[
                "DELETE FROM projects WHERE id = 0",
                "--max-writes",
                "0",
                "--fail-on",
                "delete",
                "--format",
                "json",
            ],
        ),
        0,
    );
    assert_eq!(empty["summary"]["writes"], 0);
}

#[test]
fn turning_off_foreign_keys_keeps_explicit_triggers() {
    let dir = fixture(EXAMPLE);
    let output = read_json(
        run(
            &file(&dir),
            &[DELETE, "--no-foreign-keys", "--format", "json"],
        ),
        0,
    );
    assert_eq!(output["summary"]["writes"], 2);
    assert_eq!(output["summary"]["inserts"], 1);
    assert_eq!(output["foreign_keys"], false);
}

#[test]
fn reads_a_pinned_wal_snapshot_with_a_nondefault_page_size() {
    let dir = tempdir().unwrap();
    let path = file(&dir);
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch(
            "PRAGMA page_size=1024; PRAGMA journal_mode=WAL;
        PRAGMA wal_autocheckpoint=0; CREATE TABLE t(x); INSERT INTO t VALUES(1),(2);
        BEGIN IMMEDIATE; INSERT INTO t VALUES(3);",
        )
        .unwrap();
    let wal = dir.path().join("test.sqlite-wal");
    let before = (fs::read(&path).unwrap(), fs::read(&wal).unwrap());
    let report = read_json(run(&path, &["DELETE FROM t", "--format", "json"]), 0);
    assert_eq!(report["summary"]["deletes"], 2);
    assert_eq!((fs::read(&path).unwrap(), fs::read(&wal).unwrap()), before);
    writer.execute_batch("ROLLBACK").unwrap();
    assert_eq!(
        writer
            .query_row("SELECT count(*) FROM t", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
}

#[test]
fn a_script_runs_in_order_and_drains_returning() {
    let dir = fixture("CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT);");
    let mut child = binary()
        .arg(file(&dir))
        .args(["--format", "json", "--sample", "1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            b" -- first ;\n INSERT INTO t VALUES (1,'semi;colon'),(2,'two') RETURNING *;
      /* second ; */ UPDATE t SET name = name || '!' WHERE name='semi;colon' RETURNING id;
      DELETE FROM t WHERE id=-1; ; DELETE FROM t WHERE name='two';",
        )
        .unwrap();
    let v = read_json(child.wait_with_output().unwrap(), 0);
    assert_eq!(v["statements"], 4);
    assert_eq!(v["summary"]["direct"], 4);
    assert_eq!(v["groups"][1]["samples"][0]["key"], json!([["id", "1"]]));
    assert_eq!(
        v["groups"][1]["samples"][0]["cells"][0]["after"],
        "'semi;colon!'"
    );
    assert_eq!(v["groups"][2]["statement"], 4);
}

#[test]
fn replace_and_no_op_updates_count_as_writes() {
    let dir = fixture("CREATE TABLE t(id INTEGER PRIMARY KEY); INSERT INTO t VALUES(1);");
    let v = read_json(
        run(
            &file(&dir),
            &[
                "REPLACE INTO t VALUES(1); UPDATE t SET id=id;",
                "--format",
                "json",
                "--sample",
                "1",
            ],
        ),
        0,
    );
    assert_eq!(v["summary"]["direct"], 3);
    assert_eq!(v["summary"]["deletes"], 1);
    assert_eq!(v["groups"][2]["samples"][0]["cells"], json!([]));
}

#[test]
fn samples_cover_composite_keys_virtual_columns_and_blobs() {
    let dir = fixture(
        "CREATE TABLE t(n TEXT, b BLOB, a INTEGER, PRIMARY KEY(a,n)) WITHOUT ROWID;
        INSERT INTO t VALUES('a',X'FAFF',8),('b',NULL,9);
        CREATE TABLE g(a INT, x INT AS(a*2) VIRTUAL, y INT AS(a*3) STORED, c TEXT);
        INSERT INTO g(a,c) VALUES(4,'first');",
    );
    let v = read_json(
        run(
            &file(&dir),
            &[
                "UPDATE t SET b=X'01' WHERE a=8; UPDATE g SET a=5, c='ok';",
                "--format",
                "json",
                "--sample",
                "1",
            ],
        ),
        0,
    );
    let sample = &v["groups"][0]["samples"][0];
    assert_eq!(sample["key"], json!([["n", "'a'"], ["a", "8"]]));
    assert_eq!(sample["cells"][0]["before"], "<blob 2 bytes>");
    let cells = &v["groups"][1]["samples"][0]["cells"];
    assert_eq!(cells[1], json!({"column":"y","before":"12","after":"15"}));
    assert_eq!(cells[2]["after"], "'ok'");
}

#[test]
fn deferred_constraints_are_checked_and_an_error_produces_no_partial_report() {
    let dir = fixture(
        "CREATE TABLE parent(id INTEGER PRIMARY KEY);
        CREATE TABLE child(p REFERENCES parent DEFERRABLE INITIALLY DEFERRED);",
    );
    let path = file(&dir);
    let before = fs::read(&path).unwrap();
    let err = reject(run(
        &path,
        &["INSERT INTO child VALUES(1)", "--format", "json"],
    ));
    assert!(err.contains("FOREIGN KEY"), "{err}");
    let report = read_json(
        run(
            &path,
            &[
                "INSERT INTO child VALUES(1); INSERT INTO parent VALUES(1)",
                "--format",
                "json",
            ],
        ),
        0,
    );
    assert_eq!(report["summary"]["writes"], 2);
    reject(run(
        &path,
        &["INSERT INTO parent VALUES(1); INSERT INTO parent VALUES(1)"],
    ));
    assert_eq!(before, fs::read(path).unwrap());
}

#[test]
fn runtime_function_errors_do_not_disclose_row_data() {
    let dir = fixture("CREATE TABLE t(v TEXT); INSERT INTO t VALUES('sensitive-path');");
    let err = reject(run(&file(&dir), &["UPDATE t SET v=json_extract('{}',v)"]));
    assert!(!err.contains("sensitive-path"), "{err}");
    assert!(err.contains("statement 1"), "{err}");
    let err = reject(run(&file(&dir), &["DELETE FROM missing_table"]));
    assert!(err.contains("missing_table"), "{err}");
}

#[test]
fn upserts_ignored_conflicts_and_bulk_copies_count_actual_writes() {
    let dir = fixture(
        "CREATE TABLE src(k INTEGER PRIMARY KEY, name TEXT UNIQUE);
         INSERT INTO src VALUES(1,'a'),(2,'b');
         CREATE TABLE dst(k INTEGER PRIMARY KEY, name TEXT UNIQUE);",
    );
    let v = read_json(
        run(
            &file(&dir),
            &[
                "INSERT INTO dst SELECT * FROM src;
         INSERT OR IGNORE INTO dst VALUES(1,'a');
         INSERT INTO dst VALUES(3,'b') ON CONFLICT(name) DO UPDATE SET k=excluded.k;
         WITH ids(n) AS (VALUES(1),(3)) DELETE FROM dst WHERE k IN ids RETURNING k;",
                "--format",
                "json",
                "--sample",
                "1",
            ],
        ),
        0,
    );
    assert_eq!(v["summary"]["writes"], 5);
    assert_eq!(v["summary"]["inserts"], 2);
    assert_eq!(v["summary"]["deletes"], 2);
    assert_eq!(v["groups"][1]["statement"], 3);
    assert_eq!(v["groups"][1]["operation"], "update");
    assert_eq!(v["groups"][1]["samples"][0]["key"], json!([["k", "2"]]));
}

#[test]
fn trigger_errors_do_not_disclose_row_data() {
    let dir = fixture(
        "CREATE TABLE t(secret TEXT); INSERT INTO t VALUES('sensitive-trigger-data');
         CREATE TRIGGER stop BEFORE DELETE ON t BEGIN SELECT RAISE(ABORT, OLD.secret); END;",
    );
    let err = reject(run(&file(&dir), &["DELETE FROM t"]));
    assert!(!err.contains("sensitive-trigger-data"), "{err}");
    assert!(err.contains("trigger"), "{err}");
}

#[test]
fn records_view_writes_and_respects_the_recursive_trigger_setting() {
    let dir = fixture(
        "CREATE TABLE t(n); INSERT INTO t VALUES(0);
         CREATE VIEW v AS SELECT n FROM t;
         CREATE TRIGGER raise_n INSTEAD OF UPDATE ON v BEGIN UPDATE t SET n=NEW.n; END;
         CREATE TRIGGER recurse AFTER UPDATE ON t WHEN NEW.n < 3
           BEGIN UPDATE t SET n=NEW.n + 1; END;",
    );
    let path = file(&dir);
    let sql = "UPDATE v SET n=1";
    let report = read_json(run(&path, &[sql, "--format", "json"]), 0);
    assert_eq!(report["summary"]["direct"], 0);
    assert_eq!(report["summary"]["indirect"], 2);
    assert_eq!(report["groups"][0]["table"], "t");
    let report = read_json(
        run(
            &path,
            &[
                sql,
                "--format",
                "json",
                "--recursive-triggers",
                "--fail-on",
                "indirect",
            ],
        ),
        1,
    );
    assert_eq!(report["summary"]["indirect"], 3);
    assert_eq!(report["groups"][2]["depth"], 3);
}

#[test]
fn rejects_virtual_and_shadow_table_writes() {
    let dir = fixture("CREATE VIRTUAL TABLE docs USING fts5(contents);");
    let path = file(&dir);
    for sql in [
        "INSERT INTO docs VALUES ('word')",
        "DELETE FROM docs_data",
        "DELETE FROM DOCS_DATA",
    ] {
        reject(run(&path, &[sql]));
    }
}

#[test]
fn rejects_non_dml_and_side_effects_outside_the_copy() {
    let dir = fixture(EXAMPLE);
    let path = file(&dir);
    let original = fs::read(&path).unwrap();
    for script in [
        "ATTACH DATABASE 'outside.db' AS outside",
        "VACUUM INTO 'outside.db'",
        "INSERT INTO audit_log(event,workspace) VALUES('a','b'); ATTACH 'outside.db' AS q;",
        "BEGIN; DELETE FROM deployments; COMMIT",
        "ROLLBACK",
        "SAVEPOINT mysave",
        "CREATE TABLE q(x)",
        "DROP TABLE projects",
        "ALTER TABLE projects ADD COLUMN a",
        "PRAGMA writable_schema=1",
        "PRAGMA user_version=2",
        "DELETE FROM sqlite_schema",
        "UPDATE projects SET name=load_extension('missing')",
        "SELECT 1",
        "DELETE FROM invoices WHERE id=?",
        "EXPLAIN DELETE FROM invoices",
        "UPDATE workspaces SET name=:name",
        "-- comment",
        "; ;",
        "",
    ] {
        let out = binary()
            .current_dir(dir.path())
            .arg(&path)
            .arg("--")
            .arg(script)
            .output()
            .unwrap();
        reject(out);
        assert!(!dir.path().join("outside.db").exists(), "{script}");
    }
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn does_not_create_missing_sources_or_accept_empty_or_non_database_files() {
    let dir = tempdir().unwrap();
    let path = file(&dir);
    reject(run(&path, &[DELETE]));
    assert!(!path.exists());
    for bytes in ["", "ordinary text"] {
        fs::write(&path, bytes).unwrap();
        reject(run(&path, &[DELETE]));
        assert_eq!(fs::read(&path).unwrap(), bytes.as_bytes());
    }
    reject(run(dir.path(), &[DELETE]));
}

#[test]
fn caps_snapshot_size_growth_and_execution_time() {
    let dir = fixture("CREATE TABLE t(v); INSERT INTO t VALUES (zeroblob(1100000));");
    assert!(
        reject(run(&file(&dir), &["DELETE FROM t", "--max-mib", "1"])).contains("snapshot exceeds")
    );
    let dir = fixture("CREATE TABLE t(v);");
    let err = reject(run(
        &file(&dir),
        &["INSERT INTO t VALUES (zeroblob(1100000))", "--max-mib", "1"],
    ));
    assert!(err.contains("--max-mib"), "{err}");
    let err = reject(run(
        &file(&dir),
        &[
            "WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM c WHERE i<10000000)
        INSERT INTO t SELECT sum(i) FROM c",
            "--timeout-ms",
            "1",
        ],
    ));
    assert!(err.contains("timed out"), "{err}");
}

#[test]
fn scripts_are_read_as_utf8_and_file_input_workflows_are_checked() {
    let dir = fixture(EXAMPLE);
    let path = file(&dir);
    let sql = dir.path().join("sample.sql");
    fs::write(&sql, DELETE).unwrap();
    let v = read_json(
        binary()
            .arg(&path)
            .arg("-f")
            .arg(&sql)
            .args(["--format", "json"])
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(v["summary"]["writes"], 36);
    for bytes in [
        &b"DELETE FROM deployments;\0more"[..],
        &[0xff],
        &vec![b' '; 4 * 1024 * 1024 + 1],
    ] {
        fs::write(&sql, bytes).unwrap();
        reject(binary().arg(&path).arg("-f").arg(&sql).output().unwrap());
    }
    reject(run(&path, &[DELETE, "--sample", "11"]));
    reject(run(&path, &[DELETE, "--demo"]));
}

#[test]
fn output_escapes_untrusted_schema_and_values() {
    let dir = fixture("CREATE TABLE \"t|<script>\"(x TEXT);
        INSERT INTO \"t|<script>\" VALUES('</script><script>fire()</script>' || char(27) || char(10));");
    let path = file(&dir);
    let sql = "DELETE FROM \"t|<script>\"";
    for format in ["json", "html", "text", "markdown"] {
        let out = run(&path, &[sql, "--format", format]);
        assert!(out.status.success(), "{out:?}");
        assert!(!String::from_utf8(out.stdout).unwrap().contains("fire()"));
        let out = run(&path, &[sql, "--sample", "1", "--format", format]);
        assert!(out.status.success(), "{out:?}");
        let body = String::from_utf8(out.stdout).unwrap();
        assert!(!body.contains('\x1b'));
        if format == "html" || format == "markdown" {
            assert!(!body.contains("<script>fire()"));
            assert!(!body.contains("t|<script>"));
        }
    }
}
