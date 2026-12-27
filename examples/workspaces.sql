-- A tiny hosting service. Only the first workspace is targeted by the demo.
PRAGMA foreign_keys = ON;

CREATE TABLE workspaces (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL
);
CREATE TABLE projects (
    id INTEGER PRIMARY KEY,
    workspace_id INTEGER NOT NULL REFERENCES workspaces ON DELETE CASCADE,
    name TEXT NOT NULL
);
CREATE TABLE deployments (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects ON DELETE CASCADE,
    version INTEGER NOT NULL
);
CREATE TABLE memberships (
    workspace_id INTEGER NOT NULL REFERENCES workspaces ON DELETE CASCADE,
    handle TEXT NOT NULL,
    PRIMARY KEY (workspace_id, handle)
) WITHOUT ROWID;
CREATE TABLE invoices (
    id INTEGER PRIMARY KEY,
    workspace_id INTEGER REFERENCES workspaces ON DELETE SET NULL,
    cents INTEGER NOT NULL
);
CREATE TABLE audit_log (
    id INTEGER PRIMARY KEY,
    event TEXT NOT NULL,
    workspace TEXT NOT NULL
);

CREATE TRIGGER record_removal AFTER DELETE ON workspaces
BEGIN
    INSERT INTO audit_log (event, workspace) VALUES ('workspace.removed', OLD.name);
END;

INSERT INTO workspaces VALUES (7, 'Orchard'), (8, 'Field Notes');
INSERT INTO projects VALUES (11, 7, 'api'), (12, 7, 'web'), (13, 7, 'docs'), (14, 8, 'store');
WITH RECURSIVE versions(n) AS (
    VALUES (1) UNION ALL SELECT n + 1 FROM versions WHERE n < 8
)
INSERT INTO deployments (project_id, version)
    SELECT projects.id, n FROM projects CROSS JOIN versions;
INSERT INTO memberships VALUES
    (7, 'aya'), (7, 'jo'), (7, 'lea'), (7, 'sam'), (7, 'yun'), (8, 'jo');
INSERT INTO invoices VALUES (901, 7, 2400), (902, 7, 4800), (903, 8, 1100);
